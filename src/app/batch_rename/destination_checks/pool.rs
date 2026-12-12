use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use super::{Outcome, CHECK_TIMEOUT};

const WORKERS: usize = 4;
type WorkerStarts = [Option<Instant>; WORKERS];

pub(super) struct PreviewPool {
    pool: rayon::ThreadPool,
    worker_starts: Arc<Mutex<WorkerStarts>>,
}

impl PreviewPool {
    pub(super) fn new(thread_name: &'static str) -> Result<Self, rayon::ThreadPoolBuildError> {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(WORKERS)
            .thread_name(move |i| format!("{thread_name}-{i}"))
            .build()?;
        Ok(Self {
            pool,
            worker_starts: Arc::new(Mutex::new([None; WORKERS])),
        })
    }

    pub(super) fn submit(
        &self,
        run: impl FnOnce() -> Outcome + Send + 'static,
        revision: Arc<AtomicUsize>,
    ) -> Arc<PendingCheck> {
        let pending = Arc::new(PendingCheck::default());
        let task = Arc::downgrade(&pending);
        let worker_starts = Arc::clone(&self.worker_starts);
        self.pool.spawn(move || {
            let Some(pending) = task.upgrade() else {
                return; // The preview no longer needs this check.
            };
            let worker = rayon::current_thread_index().expect("preview pool worker");
            let started = Instant::now();
            worker_starts.lock().unwrap()[worker] = Some(started);
            let _active = ActiveCheck(&worker_starts, worker);
            let _ = pending.started_at.set(started);
            drop(pending);

            let outcome = run();
            if let Some(pending) = task.upgrade() {
                let _ = pending.result.set((outcome, Instant::now()));
                revision.fetch_add(1, Ordering::Release);
            }
        });
        pending
    }

    pub(super) fn workers_stalled(&self, now: Instant) -> bool {
        all_workers_stalled(&self.worker_starts.lock().unwrap(), now)
    }
}

struct ActiveCheck<'a>(&'a Mutex<WorkerStarts>, usize);

impl Drop for ActiveCheck<'_> {
    fn drop(&mut self) {
        self.0.lock().unwrap()[self.1] = None;
    }
}

fn all_workers_stalled(worker_starts: &WorkerStarts, now: Instant) -> bool {
    worker_starts
        .iter()
        .all(|started| started.is_some_and(|at| now.duration_since(at) >= CHECK_TIMEOUT))
}

#[derive(Debug, Default)]
pub(super) struct PendingCheck {
    started_at: OnceLock<Instant>,
    result: OnceLock<(Outcome, Instant)>,
}

impl PendingCheck {
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.started_at
            .get()
            .map(|started| *started + CHECK_TIMEOUT)
    }

    pub(super) fn poll(
        &self,
        now: Instant,
        workers_stalled: impl FnOnce() -> bool,
    ) -> Option<(Outcome, Instant)> {
        if let Some(deadline) = self.deadline() {
            if let Some(&result) = self.result.get().filter(|(_, at)| *at <= deadline) {
                return Some(result);
            }
            return (now >= deadline).then_some((Outcome::TimedOut, now));
        }
        // An ordinary queue wait never counts against the check. If every
        // worker is stuck in I/O, there is no slot that can start it.
        workers_stalled().then_some((Outcome::CannotStart, now))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{destination_pool, CheckLane};
    use super::*;

    #[test]
    fn local_preview_runs_while_the_network_pool_is_busy() {
        let local = destination_pool(CheckLane::Local).unwrap();
        let network = destination_pool(CheckLane::Network).unwrap();
        let revision = Arc::new(AtomicUsize::new(0));
        let (started, ready) = std::sync::mpsc::channel();
        let mut release = Vec::new();
        let mut network_tasks = Vec::new();
        for _ in 0..WORKERS {
            let (sender, receiver) = std::sync::mpsc::channel::<()>();
            release.push(sender);
            let started = started.clone();
            network_tasks.push(network.submit(
                move || {
                    let _ = started.send(());
                    let _ = receiver.recv();
                    Outcome::Value(false)
                },
                Arc::clone(&revision),
            ));
        }
        for _ in &network_tasks {
            ready.recv_timeout(CHECK_TIMEOUT).unwrap();
        }
        assert_eq!(
            revision.load(Ordering::Acquire),
            0,
            "starting I/O alone must not invalidate the preview"
        );

        let _local = local.submit(
            move || {
                let _ = started.send(());
                Outcome::Value(false)
            },
            revision,
        );
        ready.recv_timeout(CHECK_TIMEOUT).unwrap();
        drop(release);
    }

    #[test]
    fn time_in_queue_does_not_consume_the_io_deadline() {
        let queued_at = Instant::now();
        let check = PendingCheck::default();
        let start = queued_at + 2 * CHECK_TIMEOUT;
        assert_eq!(check.poll(start, || false), None);

        check.started_at.set(start).unwrap();
        let finished_at = start + CHECK_TIMEOUT / 2;
        check
            .result
            .set((Outcome::Value(false), finished_at))
            .unwrap();
        assert_eq!(
            check.poll(finished_at, || false),
            Some((Outcome::Value(false), finished_at))
        );
    }

    #[test]
    fn a_late_io_result_cannot_authorize_a_rename() {
        let start = Instant::now();
        let check = PendingCheck::default();
        check.started_at.set(start).unwrap();
        let finished_at = start + 2 * CHECK_TIMEOUT;
        check
            .result
            .set((Outcome::Value(false), finished_at))
            .unwrap();
        assert_eq!(
            check.poll(finished_at, || false),
            Some((Outcome::TimedOut, finished_at))
        );
    }

    #[test]
    fn queued_checks_fail_only_when_all_workers_are_stalled() {
        let start = Instant::now();
        let now = start + CHECK_TIMEOUT;
        let check = PendingCheck::default();
        let mut workers = [Some(start); WORKERS];
        workers[0] = Some(now);
        assert_eq!(check.poll(now, || all_workers_stalled(&workers, now)), None);
        workers[0] = None;
        assert_eq!(check.poll(now, || all_workers_stalled(&workers, now)), None);
        workers[0] = Some(start);
        assert_eq!(
            check.poll(now, || all_workers_stalled(&workers, now)),
            Some((Outcome::CannotStart, now))
        );
    }
}
