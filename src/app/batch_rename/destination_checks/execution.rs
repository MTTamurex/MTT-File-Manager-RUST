use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, OnceLock};
use std::time::Instant;

use super::{run_before_deadline, CHECK_TIMEOUT};

static EXECUTION_CHECKS: OnceLock<Option<ExecutionChecks>> = OnceLock::new();

/// Wait only for read-only checks. The caller keeps the actual rename on its
/// file-operation thread so a mutation cannot outlive a reported timeout.
pub(crate) fn check_before_rename<T: Send + 'static>(
    check: impl FnOnce(Instant) -> T + Send + 'static,
) -> Option<T> {
    EXECUTION_CHECKS
        .get_or_init(|| {
            ExecutionChecks::new(4)
                .inspect_err(|error| log::warn!("Could not start rename execution checks: {error}"))
                .ok()
        })
        .as_ref()?
        .run(check)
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
    fn new(workers: usize) -> Result<Self, rayon::ThreadPoolBuildError> {
        Ok(Self {
            pool: rayon::ThreadPoolBuilder::new()
                .num_threads(workers)
                .thread_name(|i| format!("rename-execution-check-{i}"))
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
        check: impl FnOnce(Instant) -> T + Send + 'static,
    ) -> Option<T> {
        // Keep the slot for as long as the I/O runs, even if the caller times
        // out. If every slot is busy, skip immediately instead of queuing.
        let slot = self.try_reserve()?;
        let deadline = Instant::now() + CHECK_TIMEOUT;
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
        let checks = ExecutionChecks::new(1).unwrap();
        let slot = checks.try_reserve().unwrap();
        let (release, blocked) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        checks.pool.spawn(move || {
            let _ = blocked.recv();
            drop(slot);
            finished.send(()).unwrap();
        });

        for _ in 0..100 {
            assert_eq!(checks.run::<()>(|_| panic!("saturated check ran")), None);
        }
        release.send(()).unwrap();
        done.recv_timeout(CHECK_TIMEOUT).unwrap();
        assert_eq!(checks.run(|_| true), Some(true));
    }
}
