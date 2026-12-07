use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::infrastructure::windows::shell_operations::{
    directory_is_case_sensitive, rename_destination_unavailable,
};

mod execution;
pub(crate) use execution::check_before_rename;

static DESTINATION_POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);
const REFRESH_INTERVAL: Duration = Duration::from_secs(5);

fn destination_pool() -> Option<&'static rayon::ThreadPool> {
    DESTINATION_POOL
        .get_or_init(|| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(4)
                .thread_name(|i| format!("rename-destination-{i}"))
                .build()
                .inspect_err(|error| {
                    log::warn!("Could not start rename destination checks: {error}")
                })
                .ok()
        })
        .as_ref()
}

fn run_before_deadline<T>(deadline: Instant, check: impl FnOnce() -> T) -> Option<T> {
    (Instant::now() < deadline).then(check)
}

#[derive(Debug, Default)]
pub(super) struct DestinationChecks {
    targets: HashMap<Probe, TargetCheck>,
    waiting_for_new_target: bool,
    refreshing: bool,
    timed_out: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Probe {
    Destination(PathBuf, PathBuf),
    CaseSensitivity(PathBuf),
}

impl Probe {
    pub(super) fn run(&self) -> bool {
        match self {
            Self::Destination(source, path) => rename_destination_unavailable(source, path),
            Self::CaseSensitivity(path) => directory_is_case_sensitive(path),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Value(bool),
    TimedOut,
}

#[derive(Debug)]
struct PendingCheck {
    submitted_at: Instant,
    result: Arc<OnceLock<(Outcome, Instant)>>,
}

#[derive(Debug, Default)]
struct TargetCheck {
    visible: bool,
    last_result: Option<(Outcome, Instant)>,
    pending: Option<PendingCheck>,
}

#[derive(Debug)]
pub(crate) struct CheckStatus {
    pub waiting_for_new_target: bool,
    pub refreshing: bool,
    pub timed_out: bool,
}

impl DestinationChecks {
    /// Only checks submitted after this request can confirm a cached exclusion.
    pub(super) fn recheck_occupied(&mut self) -> bool {
        let mut rechecking = false;
        for (probe, check) in &mut self.targets {
            if matches!(probe, Probe::Destination(..))
                && check
                    .last_result
                    .is_some_and(|(outcome, _)| outcome == Outcome::Value(true))
            {
                check.last_result = None;
                check.pending = None;
                rechecking = true;
            }
        }
        rechecking
    }

    pub(super) fn lookup(&mut self, probe: Probe) -> bool {
        let fallback = matches!(probe, Probe::Destination(..));
        let check = self.targets.entry(probe.clone()).or_default();
        check.visible = true;

        if let Some(pending) = &check.pending {
            let deadline = pending.submitted_at + CHECK_TIMEOUT;
            if let Some(&result) = pending.result.get().filter(|(_, at)| *at <= deadline) {
                check.last_result = Some(result);
                check.pending = None;
            } else if Instant::now() >= deadline {
                check.last_result = Some((Outcome::TimedOut, Instant::now()));
                check.pending = None;
            }
        }

        if check.pending.is_none()
            && check
                .last_result
                .is_none_or(|(_, at)| at.elapsed() >= REFRESH_INTERVAL)
        {
            let Some(pool) = destination_pool() else {
                return fallback;
            };
            let result = Arc::new(OnceLock::new());
            let task = Arc::downgrade(&result);
            let submitted_at = Instant::now();
            let deadline = submitted_at + CHECK_TIMEOUT;
            check.pending = Some(PendingCheck {
                submitted_at,
                result,
            });
            pool.spawn(move || {
                // A queued check can be discarded when its destination changes.
                if task.strong_count() == 0 {
                    return;
                }
                let Some(value) = run_before_deadline(deadline, || probe.run()) else {
                    return;
                };
                if let Some(result) = task.upgrade() {
                    let _ = result.set((Outcome::Value(value), Instant::now()));
                }
            });
        }

        self.refreshing |= check.pending.is_some();
        self.waiting_for_new_target |= check.last_result.is_none();
        self.timed_out |= check
            .last_result
            .is_some_and(|(outcome, _)| outcome == Outcome::TimedOut);
        // Keep the last result during refresh. The rename worker checks again
        // before using the destination.
        match check.last_result {
            Some((Outcome::Value(value), _)) => value,
            Some((Outcome::TimedOut, _)) => fallback,
            None => false,
        }
    }

    pub(super) fn finish_frame(&mut self) -> CheckStatus {
        self.targets
            .retain(|_, check| std::mem::take(&mut check.visible));
        CheckStatus {
            waiting_for_new_target: std::mem::take(&mut self.waiting_for_new_target),
            refreshing: std::mem::take(&mut self.refreshing),
            timed_out: std::mem::take(&mut self.timed_out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(path: &std::path::Path) -> Probe {
        Probe::Destination(path.to_owned(), path.to_owned())
    }

    #[test]
    fn overdue_queued_checks_do_not_start_io() {
        assert!(
            run_before_deadline::<()>(Instant::now(), || panic!("expired check ran")).is_none()
        );
    }

    #[test]
    fn execution_check_returns_a_result_within_its_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.txt");
        assert_eq!(
            check_before_rename(move |_| rename_destination_unavailable(&path, &path)),
            Some(false)
        );
    }

    #[test]
    fn new_target_is_scheduled_without_waiting_for_the_obsolete_check() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("first.txt");
        let new = dir.path().join("second.txt");
        let mut checks = DestinationChecks::default();
        checks.targets.insert(
            target(&old),
            TargetCheck {
                pending: Some(PendingCheck {
                    submitted_at: Instant::now(),
                    result: Arc::new(OnceLock::new()),
                }),
                ..TargetCheck::default()
            },
        );
        let new_target = Probe::Destination(old.clone(), new);
        checks.lookup(new_target.clone());
        assert!(checks.finish_frame().waiting_for_new_target);
        assert!(!checks.targets.contains_key(&target(&old)));
        assert!(checks.targets[&new_target].pending.is_some());
    }

    #[test]
    fn refreshing_a_known_target_does_not_block_apply() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.txt");
        let mut checks = DestinationChecks::default();
        checks.targets.insert(
            target(&path),
            TargetCheck {
                last_result: Some((Outcome::Value(false), Instant::now() - REFRESH_INTERVAL)),
                ..TargetCheck::default()
            },
        );

        assert!(!checks.lookup(target(&path)));
        let status = checks.finish_frame();
        assert!(status.refreshing);
        assert!(!status.waiting_for_new_target);
    }

    #[test]
    fn submitting_discards_a_result_from_before_the_click() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.txt");
        let key = target(&path);
        let result = Arc::new(OnceLock::new());
        let mut checks = DestinationChecks::default();
        checks.targets.insert(
            key.clone(),
            TargetCheck {
                last_result: Some((Outcome::Value(true), Instant::now())),
                pending: Some(PendingCheck {
                    submitted_at: Instant::now(),
                    result: result.clone(),
                }),
                ..TargetCheck::default()
            },
        );
        assert!(checks.recheck_occupied());
        result.set((Outcome::Value(true), Instant::now())).unwrap();
        checks.lookup(key.clone());
        assert!(checks.finish_frame().waiting_for_new_target);
        let fresh = checks
            .targets
            .get_mut(&key)
            .unwrap()
            .pending
            .take()
            .unwrap();
        assert!(!Arc::ptr_eq(&result, &fresh.result));
        // Publish a fresh response deterministically rather than racing actual I/O.
        let available = Arc::new(OnceLock::new());
        available
            .set((Outcome::Value(false), Instant::now()))
            .unwrap();
        checks.targets.get_mut(&key).unwrap().pending = Some(PendingCheck {
            submitted_at: fresh.submitted_at,
            result: available,
        });
        assert!(!checks.lookup(key));
        assert!(!checks.finish_frame().waiting_for_new_target);
    }

    #[test]
    fn a_queued_or_blocked_check_stops_holding_the_batch_after_its_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.txt");
        let result = Arc::new(OnceLock::new());
        let mut checks = DestinationChecks::default();
        checks.targets.insert(
            target(&path),
            TargetCheck {
                pending: Some(PendingCheck {
                    submitted_at: Instant::now() - CHECK_TIMEOUT - Duration::from_secs(1),
                    result: result.clone(),
                }),
                ..TargetCheck::default()
            },
        );
        result.set((Outcome::Value(false), Instant::now())).unwrap();

        assert!(
            checks.lookup(target(&path)),
            "a late response does not authorize renaming"
        );
        let status = checks.finish_frame();
        assert!(status.timed_out);
        assert!(!status.refreshing);
        assert!(!status.waiting_for_new_target);
    }
}
