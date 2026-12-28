//! Watcher activity, media stability and recently completed destination roots.
use super::FileStabilitySnapshot;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime};

const STABILITY_STATE_CAP: usize = 8192;
const STABILITY_STATE_TTL: Duration = Duration::from_secs(15 * 60);
const WRITE_ACTIVITY_STATE_CAP: usize = 8192;
const WRITE_ACTIVITY_STATE_TTL: Duration = Duration::from_secs(2 * 60);
const COMPLETED_WRITE_STATE_TTL: Duration = Duration::from_secs(5 * 60);
const PRUNE_INTERVAL: Duration = Duration::from_secs(30);

struct FileStabilityState {
    snapshot: FileStabilitySnapshot,
    stable_since: Instant,
    last_seen: Instant,
}

/// Capture both clocks when I/O ends, before preparing or queueing UI events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteCompletion {
    completed_at_system: SystemTime,
    recorded_at: Instant,
}

impl WriteCompletion {
    pub(crate) fn now() -> Self {
        Self {
            recorded_at: Instant::now(),
            completed_at_system: SystemTime::now(),
        }
    }

    pub(crate) fn system_time(self) -> SystemTime {
        self.completed_at_system
    }

    pub(crate) fn clear_write_activity(self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        // Build once outside both locks. Move the same keys into the completion
        // cache without collapsing a partial set of files into their parent.
        CACHES.complete(paths.iter().cloned().collect(), self);
    }
}

#[derive(Default)]
struct CompletedWrites {
    entries: HashMap<PathBuf, WriteCompletion>,
    expiry: Option<ExpiryWindow>,
    prune_not_before: Option<Instant>,
}

struct ExpiryWindow {
    first_expired_after: Instant,
    all_expired_after: Instant,
}

impl CompletedWrites {
    // After idle, detach even a very large batch in constant time. The caller
    // drops its paths and bucket allocation after releasing the mutex.
    fn expire(&mut self, now: Instant) -> Option<HashMap<PathBuf, WriteCompletion>> {
        let window = self.expiry.as_mut()?;
        if now > window.all_expired_after {
            self.expiry = None;
            return Some(std::mem::take(&mut self.entries));
        }
        // Late batches can move the first deadline back, but cannot shorten
        // the interval between partial scans.
        if now > window.first_expired_after
            && self.prune_not_before.is_none_or(|limit| now >= limit)
        {
            let mut next = window.all_expired_after;
            self.entries.retain(|_, state| {
                let deadline = state.recorded_at + COMPLETED_WRITE_STATE_TTL;
                if now > deadline {
                    return false;
                }
                next = next.min(deadline);
                true
            });
            window.first_expired_after = next;
            self.prune_not_before = Some(now + PRUNE_INTERVAL);
        }
        None
    }
}

struct PathCache<T> {
    entries: HashMap<PathBuf, T>,
    last_prune: Option<Instant>,
}

impl<T> Default for PathCache<T> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            last_prune: None,
        }
    }
}

impl<T> PathCache<T> {
    // A large live batch can exceed the threshold for minutes. Reclaim stale
    // entries periodically on writes; lookups check the relevant timestamps.
    fn prune_if_due(
        &mut self,
        now: Instant,
        threshold: usize,
        ttl: Duration,
        timestamp: impl Fn(&T) -> Instant,
    ) {
        if self.entries.len() > threshold
            && self
                .last_prune
                .is_none_or(|last| now.duration_since(last) >= PRUNE_INTERVAL)
        {
            self.entries
                .retain(|_, state| now.duration_since(timestamp(state)) <= ttl);
            self.last_prune = Some(now);
        }
    }
}

#[derive(Default)]
struct WriteCaches {
    activity: Mutex<PathCache<Instant>>,
    stability: Mutex<PathCache<FileStabilityState>>,
    completed: Mutex<CompletedWrites>,
}

static CACHES: LazyLock<WriteCaches> = LazyLock::new(WriteCaches::default);

#[cfg(test)]
thread_local! {
    static ROOT_PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

// Enumerate component prefixes accepted by Path::starts_with. A rooted
// Windows path's ancestors stop at the root, omitting e.g. `C:` and `""`.
fn any_matching_root(path: &Path, mut matches: impl FnMut(&Path) -> bool) -> bool {
    #[cfg(test)]
    let mut matches = |root: &Path| {
        ROOT_PROBES.set(ROOT_PROBES.get() + 1);
        matches(root)
    };

    if path.ancestors().any(&mut matches) {
        return true;
    }
    if let Some(Component::Prefix(prefix)) = path.components().next() {
        if matches(Path::new(prefix.as_os_str())) {
            return true;
        }
    }
    matches(Path::new(""))
}

impl WriteCaches {
    fn clear_matching(&self, covered: impl Fn(&Path, Instant) -> bool) {
        self.activity
            .lock()
            .entries
            .retain(|path, seen_at| !covered(path, *seen_at));
        self.stability
            .lock()
            .entries
            .retain(|path, state| !covered(path, state.last_seen));
    }

    fn clear_roots(&self, roots: &HashSet<PathBuf>, through: Option<Instant>) {
        let Some(first) = roots.iter().next() else {
            return;
        };
        self.clear_matching(|path, seen_at| {
            if through.is_some_and(|cutoff| seen_at > cutoff) {
                return false;
            }
            if roots.len() == 1 {
                path.starts_with(first)
            } else {
                any_matching_root(path, |root| roots.contains(root))
            }
        });
    }

    fn complete(&self, roots: HashSet<PathBuf>, state: WriteCompletion) {
        self.clear_roots(&roots, Some(state.recorded_at));
        self.remember(roots, state);
    }

    fn with_completed<R>(&self, now: Instant, apply: impl FnOnce(&mut CompletedWrites) -> R) -> R {
        let mut cache = self.completed.lock();
        let expired = cache.expire(now);
        let result = apply(&mut cache);
        drop(cache);
        drop(expired);
        result
    }

    fn remember(&self, roots: HashSet<PathBuf>, state: WriteCompletion) {
        self.with_completed(state.recorded_at, |cache| {
            let deadline = state.recorded_at + COMPLETED_WRITE_STATE_TTL;
            let window = cache.expiry.get_or_insert(ExpiryWindow {
                first_expired_after: deadline,
                all_expired_after: deadline,
            });
            window.first_expired_after = window.first_expired_after.min(deadline);
            window.all_expired_after = window.all_expired_after.max(deadline);
            // A larger batch may finish indexing after a later completion.
            if cache.entries.is_empty() {
                cache.entries.reserve(roots.len());
            }
            for root in roots {
                let latest = cache.entries.entry(root).or_insert(state);
                if latest.recorded_at < state.recorded_at {
                    *latest = state;
                }
            }
        });
    }

    fn covers(
        &self,
        path: &Path,
        clock: impl Fn() -> Instant,
        read_modified: impl FnOnce() -> Option<SystemTime>,
    ) -> bool {
        let matches = |modified: Option<SystemTime>| {
            let now = clock();
            self.with_completed(now, |cache| {
                !cache.entries.is_empty()
                    && any_matching_root(path, |root| {
                        cache.entries.get(root).is_some_and(|state| {
                            now.duration_since(state.recorded_at) <= COMPLETED_WRITE_STATE_TTL
                                && modified.is_none_or(|time| time <= state.completed_at_system)
                        })
                    })
            })
        };
        // Probe only possible echoes, outside the mutex. A slow read can cross
        // an expiry, and an older child must not hide a newer parent.
        matches(None) && read_modified().is_some_and(|time| matches(Some(time)))
    }

    fn mark_activity(&self, path: &Path, seen_at: Instant, now: Instant) {
        let mut cache = self.activity.lock();
        cache.prune_if_due(
            now,
            WRITE_ACTIVITY_STATE_CAP,
            WRITE_ACTIVITY_STATE_TTL,
            |t| *t,
        );
        // Notifications can be drained out of order, including after the TTL.
        let seen_at = seen_at.min(now);
        if let Some(latest) = cache.entries.get_mut(path) {
            *latest = (*latest).max(seen_at);
        } else {
            cache.entries.insert(path.to_owned(), seen_at);
        }
    }

    fn baseline(&self, path: &Path, now: Instant) -> Option<Instant> {
        let mut cache = self.activity.lock();
        let seen_at = *cache.entries.get(path)?;
        if now.duration_since(seen_at) > WRITE_ACTIVITY_STATE_TTL {
            cache.entries.remove(path);
            return None;
        }
        Some(seen_at)
    }
}

/// Delayed watcher events for a completed destination are echoes of the
/// operation only while its current mtime is covered by that completion.
pub fn covers_completed_write(path: &Path) -> bool {
    CACHES.covers(path, Instant::now, || {
        std::fs::metadata(path).ok()?.modified().ok()
    })
}

fn is_media_file(path: &Path) -> bool {
    let ext = match path.extension().and_then(|e| e.to_str()) {
        Some(e) => e,
        None => return false,
    };

    let lower = ext.to_ascii_lowercase();
    lower == "ts"
        || crate::infrastructure::windows::file_type::is_video_extension(&lower)
        || crate::infrastructure::windows::file_type::is_image_extension(&lower)
}

pub fn mark_recent_write_activity(path: &Path) {
    mark_recent_write_activity_at(path, Instant::now());
}

pub fn mark_recent_write_activity_at(path: &Path, seen_at: Instant) {
    if !is_media_file(path) || covers_completed_write(path) {
        return;
    }
    CACHES.mark_activity(path, seen_at, Instant::now());
}

pub(super) fn recent_write_activity_baseline(path: &Path) -> Option<Instant> {
    if !is_media_file(path) {
        return None;
    }
    CACHES.baseline(path, Instant::now())
}

/// Forget watcher activity and the stability baseline for this path and descendants.
pub fn clear_write_activity_for_path(path: &Path) {
    CACHES.clear_matching(|candidate, _| candidate.starts_with(path));
}

/// Batch variant of [`clear_write_activity_for_path`].
pub fn clear_write_activity_for_paths(paths: &[PathBuf]) {
    CACHES.clear_roots(&paths.iter().cloned().collect(), None);
}

/// Clear the reported destinations and suppress delayed watcher echoes for
/// files with mtimes at or before completion.
pub fn clear_write_activity_after_completed_file_operation(paths: &[PathBuf]) {
    WriteCompletion::now().clear_write_activity(paths);
}

impl PathCache<FileStabilityState> {
    fn observe(
        &mut self,
        path: &Path,
        snapshot: FileStabilitySnapshot,
        baseline: Instant,
        now: Instant,
    ) -> Instant {
        // Stability history was only age-limited above the size threshold.
        // Check the touched entry even between periodic sweeps.
        let check_age = self.entries.len() > STABILITY_STATE_CAP;
        if let Some(state) = self.entries.get_mut(path).filter(|state| {
            !check_age || now.duration_since(state.last_seen) <= STABILITY_STATE_TTL
        }) {
            state.last_seen = now;
            if state.snapshot != snapshot {
                state.snapshot = snapshot;
                state.stable_since = now;
            } else {
                state.stable_since = state.stable_since.max(baseline);
            }
            return state.stable_since;
        }

        self.prune_if_due(now, STABILITY_STATE_CAP, STABILITY_STATE_TTL, |s| {
            s.last_seen
        });
        self.entries.insert(
            path.to_path_buf(),
            FileStabilityState {
                snapshot,
                stable_since: baseline,
                last_seen: now,
            },
        );
        baseline
    }
}

/// Respect both the last watcher baseline and changes observed between probes.
pub(super) fn is_stable_enough_with_duration(
    path: &Path,
    snapshot: FileStabilitySnapshot,
    recent_write_baseline: Instant,
    required_duration: Duration,
) -> bool {
    let mut cache = CACHES.stability.lock();
    let now = Instant::now();
    let stable_since = cache.observe(path, snapshot, recent_write_baseline, now);
    now.duration_since(stable_since) >= required_duration
}

#[cfg(test)]
mod tests;
