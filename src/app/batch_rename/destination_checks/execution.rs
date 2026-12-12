use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, OnceLock};
use std::time::Instant;

use super::{directory_requires_network_lane, run_before_deadline, CheckLane, CHECK_TIMEOUT};

/// Wait only for read-only checks. The caller keeps the actual rename on its
/// file-operation thread so a mutation cannot outlive a reported timeout.
pub(crate) fn check_before_rename<T: Send + 'static>(
    path: PathBuf,
    check: impl FnOnce(PathBuf, Instant) -> T + Send + 'static,
) -> Option<T> {
    static LOCAL: OnceLock<Option<ExecutionChecks>> = OnceLock::new();
    static NETWORK: OnceLock<Option<ExecutionChecks>> = OnceLock::new();
    static ROUTING: OnceLock<Option<ExecutionChecks>> = OnceLock::new();
    // Routing and the check share one deadline per item.
    let deadline = Instant::now() + CHECK_TIMEOUT;
    let mut lane = CheckLane::for_path(&path);
    if lane == CheckLane::Local && path.is_absolute() {
        let directory = path.parent().unwrap_or(&path).to_owned();
        if execution_pool(&ROUTING, "rename-execution-route")?.run(deadline, move |_| {
            directory_requires_network_lane(&directory)
        })? {
            lane = CheckLane::Network;
        }
    }
    let pool = match lane {
        CheckLane::Local => execution_pool(&LOCAL, "rename-execution-local"),
        CheckLane::Network => execution_pool(&NETWORK, "rename-execution-network"),
    }?;
    pool.run(deadline, move |deadline| check(path, deadline))
}

fn execution_pool(
    pool: &'static OnceLock<Option<ExecutionChecks>>,
    name: &'static str,
) -> Option<&'static ExecutionChecks> {
    pool.get_or_init(|| {
        ExecutionChecks::new(4, name)
            .inspect_err(|error| log::warn!("Could not start {name} checks: {error}"))
            .ok()
    })
    .as_ref()
}

struct ExecutionChecks {
    pool: rayon::ThreadPool,
    available: Arc<AtomicUsize>,
}

struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

impl ExecutionChecks {
    fn new(workers: usize, name: &'static str) -> Result<Self, rayon::ThreadPoolBuildError> {
        Ok(Self {
            pool: rayon::ThreadPoolBuilder::new()
                .num_threads(workers)
                .thread_name(move |i| format!("{name}-{i}"))
                .build()?,
            available: Arc::new(AtomicUsize::new(workers)),
        })
    }

    fn try_reserve(&self) -> Option<Slot> {
        self.available
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                count.checked_sub(1)
            })
            .ok()?;
        Some(Slot(self.available.clone()))
    }

    fn run<T: Send + 'static>(
        &self,
        deadline: Instant,
        check: impl FnOnce(Instant) -> T + Send + 'static,
    ) -> Option<T> {
        // Keep the slot for as long as the I/O runs, even if the caller times
        // out. If every slot is busy, skip immediately instead of queuing.
        let slot = self.try_reserve()?;
        let (sender, receiver) = mpsc::channel();
        self.pool.spawn(move || {
            let result = run_before_deadline(deadline, || check(deadline));
            let finished_at = Instant::now();
            drop(slot);
            if let Some(value) = result {
                let _ = sender.send((value, finished_at));
            }
        });
        let (value, finished_at) = receiver
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()?;
        (finished_at <= deadline).then_some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_execution_pool_does_not_make_later_items_wait() {
        let checks = ExecutionChecks::new(1, "rename-execution-test").unwrap();
        let slot = checks.try_reserve().unwrap();
        let (release, blocked) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        checks.pool.spawn(move || {
            let _ = blocked.recv();
            drop(slot);
            finished.send(()).unwrap();
        });

        let deadline = Instant::now() + CHECK_TIMEOUT;
        for _ in 0..100 {
            assert_eq!(
                checks.run::<()>(deadline, |_| panic!("saturated check ran")),
                None
            );
        }
        release.send(()).unwrap();
        done.recv_timeout(CHECK_TIMEOUT).unwrap();
        assert_eq!(
            checks.run(Instant::now() + CHECK_TIMEOUT, |_| true),
            Some(true)
        );
    }

    #[test]
    fn an_expired_item_deadline_skips_the_check() {
        let checks = ExecutionChecks::new(1, "rename-execution-test").unwrap();
        assert_eq!(
            checks.run::<()>(Instant::now(), |_| panic!("expired check ran")),
            None
        );
    }
}
