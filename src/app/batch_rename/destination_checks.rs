use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::infrastructure::windows::shell_operations::{
    directory_is_case_sensitive, rename_destination_unavailable,
};

mod execution;
mod pool;
mod routing;
pub(crate) use execution::check_before_rename;
use pool::{PendingCheck, PreviewPool};
use routing::{directory_requires_network_lane, CheckLane};

const CHECK_TIMEOUT: Duration = Duration::from_secs(5);
const REFRESH_INTERVAL: Duration = Duration::from_secs(5);

fn destination_pool(lane: CheckLane) -> Option<&'static PreviewPool> {
    static LOCAL: OnceLock<Option<PreviewPool>> = OnceLock::new();
    static NETWORK: OnceLock<Option<PreviewPool>> = OnceLock::new();
    let (pool, name) = match lane {
        CheckLane::Local => (&LOCAL, "rename-preview-local"),
        CheckLane::Network => (&NETWORK, "rename-preview-network"),
    };
    pool.get_or_init(|| {
        PreviewPool::new(name)
            .inspect_err(|error| log::warn!("Could not start {name} checks: {error}"))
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
    drive_lanes: HashMap<u8, CheckLane>,
    deferred_directories: HashSet<PathBuf>,
    revision: Arc<AtomicUsize>,
    recheck_at: Option<Instant>,
    waiting_for_new_target: bool,
    refreshing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Probe {
    /// Returns the directory attribute of the entry itself, or SourceUnavailable.
    Source(PathBuf),
    Destination(PathBuf, PathBuf),
    CaseSensitivity(PathBuf),
    DirectoryRoute(PathBuf),
}

impl Probe {
    fn path(&self) -> &Path {
        match self {
            Self::Source(path)
            | Self::CaseSensitivity(path)
            | Self::Destination(_, path)
            | Self::DirectoryRoute(path) => path,
        }
    }

    fn directory(&self) -> &Path {
        match self {
            Self::Source(path) | Self::Destination(_, path) => path.parent().unwrap_or(path),
            Self::CaseSensitivity(path) | Self::DirectoryRoute(path) => path,
        }
    }

    pub(super) fn run(&self) -> Outcome {
        match self {
            Self::Source(path) => {
                use std::os::windows::fs::MetadataExt;
                use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
                path.symlink_metadata()
                    .map_or(Outcome::SourceUnavailable, |metadata| {
                        Outcome::Value(metadata.file_attributes() & FILE_ATTRIBUTE_DIRECTORY.0 != 0)
                    })
            }
            Self::Destination(source, path) => {
                Outcome::Value(rename_destination_unavailable(source, path))
            }
            Self::CaseSensitivity(path) => Outcome::Value(directory_is_case_sensitive(path)),
            Self::DirectoryRoute(path) => Outcome::Value(directory_requires_network_lane(path)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Value(bool),
    SourceUnavailable,
    Pending,
    TimedOut,
    CannotStart,
}

#[derive(Debug, Default)]
struct TargetCheck {
    lane: Option<CheckLane>,
    visible: bool,
    last_result: Option<(Outcome, Instant)>,
    pending: Option<Arc<PendingCheck>>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CheckStatus {
    pub waiting_for_new_target: bool,
    pub refreshing: bool,
    pub has_targets: bool,
    pub(crate) recheck_at: Option<Instant>,
}

impl DestinationChecks {
    /// Only checks submitted after the click can confirm the submitted preview.
    pub(super) fn restart(&mut self) {
        *self = Self::default();
    }

    pub(super) fn revision(&self) -> usize {
        self.revision.load(Ordering::Acquire)
    }

    pub(super) fn lookup(&mut self, probe: Probe, refresh_existing: bool) -> Outcome {
        let mut lane = CheckLane::for_preview(probe.path(), &mut self.drive_lanes);
        let directory = probe.directory();
        if lane == CheckLane::Local && directory.is_absolute() {
            static ROUTING: OnceLock<Option<PreviewPool>> = OnceLock::new();
            let pool = ROUTING
                .get_or_init(|| PreviewPool::new("rename-preview-route").ok())
                .as_ref();
            let route_probe = Probe::DirectoryRoute(directory.to_owned());
            let route = self.lookup_routed(route_probe.clone(), lane, pool, refresh_existing);
            let reclassifying = self.targets[&route_probe].pending.is_some();
            match route {
                Outcome::Value(true) => lane = CheckLane::Network,
                Outcome::Value(false) => {}
                Outcome::Pending => {
                    if !self.deferred_directories.contains(directory) {
                        self.deferred_directories.insert(directory.to_owned());
                    }
                    return Outcome::Pending;
                }
                waiting_or_error => return waiting_or_error,
            }
            if reclassifying {
                return self.cached_while_reclassifying(probe, lane);
            }
        }
        self.lookup_routed(probe, lane, destination_pool(lane), refresh_existing)
    }

    /// Keep showing completed results while a cached route refreshes, but start
    /// no I/O until the directory is classified again.
    fn cached_while_reclassifying(&mut self, probe: Probe, lane: CheckLane) -> Outcome {
        let cached = self
            .targets
            .get_mut(&probe)
            .filter(|check| check.lane == Some(lane))
            .and_then(|check| Some((check.last_result?, check)));
        let Some(((outcome, _), check)) = cached else {
            self.deferred_directories
                .insert(probe.directory().to_owned());
            self.waiting_for_new_target = true;
            return Outcome::Pending;
        };
        check.visible = true;
        if check
            .pending
            .as_ref()
            .is_some_and(|pending| pending.deadline().is_none())
        {
            check.pending = None; // Still queued: it must not start on a stale route.
        }
        outcome
    }

    fn lookup_routed(
        &mut self,
        probe: Probe,
        lane: CheckLane,
        pool: Option<&PreviewPool>,
        refresh_existing: bool,
    ) -> Outcome {
        let check = self.targets.entry(probe.clone()).or_default();
        if check.lane != Some(lane) {
            *check = TargetCheck {
                lane: Some(lane),
                ..TargetCheck::default()
            };
        }
        check.visible = true;
        let now = Instant::now();

        if let Some(pending) = &check.pending {
            if let Some(result) =
                pending.poll(now, || pool.is_some_and(|pool| pool.workers_stalled(now)))
            {
                check.last_result = Some(result);
                check.pending = None;
            }
        }

        if check.pending.is_none()
            && check
                .last_result
                .is_none_or(|(_, at)| refresh_existing && now >= at + REFRESH_INTERVAL)
        {
            match pool {
                Some(pool) => {
                    check.pending =
                        Some(pool.submit(move || probe.run(), Arc::clone(&self.revision)));
                }
                None => check.last_result = Some((Outcome::CannotStart, now)),
            }
        }

        let recheck_at = if let Some(pending) = &check.pending {
            // Queued work has no deadline. Check the pool periodically in case
            // all its workers are still busy with a previous dialog.
            Some(pending.deadline().unwrap_or(now + CHECK_TIMEOUT))
        } else if refresh_existing {
            check.last_result.map(|(_, at)| at + REFRESH_INTERVAL)
        } else {
            None
        };
        if let Some(at) = recheck_at {
            self.recheck_at = Some(self.recheck_at.map_or(at, |current| current.min(at)));
        }

        self.refreshing |= check.pending.is_some();
        self.waiting_for_new_target |= check.last_result.is_none();
        // Keep the cached result visible while it refreshes.
        check
            .last_result
            .map_or(Outcome::Pending, |(outcome, _)| outcome)
    }

    pub(super) fn finish_frame(&mut self) -> CheckStatus {
        let deferred = &self.deferred_directories;
        self.targets.retain(|probe, check| {
            if std::mem::take(&mut check.visible) {
                return true;
            }
            if !matches!(probe, Probe::DirectoryRoute(_)) && deferred.contains(probe.directory()) {
                // Keep completed results until the route is known again. The
                // stale queue entry must not start I/O while the route is unknown.
                check.pending = None;
                return check.last_result.is_some();
            }
            false
        });
        self.deferred_directories.clear();
        CheckStatus {
            waiting_for_new_target: std::mem::take(&mut self.waiting_for_new_target),
            refreshing: std::mem::take(&mut self.refreshing),
            has_targets: !self.targets.is_empty(),
            recheck_at: self.recheck_at.take(),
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
    fn expired_execution_checks_do_not_start_io() {
        assert!(
            run_before_deadline::<()>(Instant::now(), || panic!("expired check ran")).is_none()
        );
    }

    #[test]
    fn execution_check_returns_a_result_within_its_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.txt");
        assert_eq!(
            check_before_rename(path, |path, _| rename_destination_unavailable(&path, &path)),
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
                pending: Some(Arc::new(PendingCheck::default())),
                ..TargetCheck::default()
            },
        );
        let new_target = Probe::Destination(old.clone(), new);
        checks.lookup_routed(
            new_target.clone(),
            CheckLane::Local,
            destination_pool(CheckLane::Local),
            true,
        );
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
                lane: Some(CheckLane::Local),
                last_result: Some((Outcome::Value(false), Instant::now() - REFRESH_INTERVAL)),
                ..TargetCheck::default()
            },
        );

        assert_eq!(
            checks.lookup_routed(
                target(&path),
                CheckLane::Local,
                destination_pool(CheckLane::Local),
                true
            ),
            Outcome::Value(false)
        );
        let status = checks.finish_frame();
        assert!(status.refreshing);
        assert!(!status.waiting_for_new_target);
    }

    #[test]
    fn confirmation_does_not_refresh_an_already_completed_check() {
        let mut checks = DestinationChecks::default();
        let probe = Probe::Source("file.txt".into());
        checks.targets.insert(
            probe.clone(),
            TargetCheck {
                lane: Some(CheckLane::Local),
                last_result: Some((Outcome::Value(false), Instant::now() - 2 * REFRESH_INTERVAL)),
                ..TargetCheck::default()
            },
        );

        assert_eq!(checks.lookup(probe.clone(), false), Outcome::Value(false));
        assert!(checks.targets[&probe].pending.is_none());
        let status = checks.finish_frame();
        assert!(!status.refreshing);
        assert!(!status.waiting_for_new_target);
    }

    #[test]
    fn submitting_discards_a_result_from_before_the_click() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.txt");
        let key = Probe::Source(path);
        let pending = Arc::new(PendingCheck::default());
        let previous = Arc::downgrade(&pending);
        let mut checks = DestinationChecks::default();
        checks.targets.insert(
            key.clone(),
            TargetCheck {
                last_result: Some((Outcome::Value(false), Instant::now())),
                pending: Some(pending),
                ..TargetCheck::default()
            },
        );
        checks.restart();
        assert!(previous.upgrade().is_none());
        assert_eq!(
            checks.lookup_routed(
                key.clone(),
                CheckLane::Local,
                destination_pool(CheckLane::Local),
                false
            ),
            Outcome::Pending
        );
        assert!(checks.finish_frame().waiting_for_new_target);
        assert!(checks.targets[&key].pending.is_some());
    }
}
