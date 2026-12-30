//! Nonblocking, periodically refreshed cache of per-file sync badges, filled by
//! one worker thread that owns its own COM apartment.
//!
//! A Shell call cannot be cancelled, so a provider that stops answering can hold
//! the worker forever. A watchdog notices a call running past [`STALL_LIMIT`]
//! and stops using the worker until that call returns: callers then get `None`
//! and keep the attribute-based badges.

use std::collections::HashSet;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, Sender};
use eframe::egui;
use lru::LruCache;
use parking_lot::Mutex;

use crate::domain::file_entry::SyncStatus;

const REFRESH_INTERVAL: Duration = Duration::from_secs(5);
/// Entries this close to [`REFRESH_INTERVAL`] are refreshed with the one that
/// woke the UI: answers that arrived one after another then share one wake,
/// and a wake that egui delivers a frame early still finds its entry due.
const REFRESH_WINDOW: Duration = Duration::from_secs(1);
/// How soon to look again while the worker is stalled or its queue is full.
const RETRY_INTERVAL: Duration = Duration::from_secs(1);
/// How long one query may run before the worker counts as stalled.
const STALL_LIMIT: Duration = Duration::from_secs(10);

struct CachedStatus {
    status: Option<SyncStatus>,
    checked_at: Instant,
}

struct State {
    entries: LruCache<PathBuf, CachedStatus>,
    pending: HashSet<PathBuf>,
    /// When the query in progress started; `None` while the worker is idle.
    busy_since: Option<Instant>,
    /// Whether the current stall has been logged.
    stall_reported: bool,
}

fn is_stalled(busy_since: Option<Instant>, now: Instant) -> bool {
    busy_since.is_some_and(|started| now.saturating_duration_since(started) >= STALL_LIMIT)
}

/// Whether an answer changes the badge callers show: an unknown entry and an
/// unknown answer both read as `None`.
fn answer_changes_badge(previous: Option<&CachedStatus>, answer: Option<SyncStatus>) -> bool {
    previous.and_then(|entry| entry.status) != answer
}

/// Whether an entry checked `age` ago should be queried again.
fn is_due(age: Duration) -> bool {
    age + REFRESH_WINDOW >= REFRESH_INTERVAL
}

/// When the caller should look at `path` again. A fresh entry is looked at
/// when it reaches the refresh interval; a queued query wakes the UI itself if
/// its answer changes the badge, so only a request the full queue refused
/// needs a quick retry.
fn next_check(age: Option<Duration>, queued: bool) -> Duration {
    match age {
        Some(age) if !is_due(age) => REFRESH_INTERVAL - age,
        _ if queued => REFRESH_INTERVAL,
        _ => RETRY_INTERVAL,
    }
}

struct Request {
    path: PathBuf,
    target: Target,
}

enum Target {
    Badge(egui::Context),
    Reader(Sender<Option<SyncStatus>>),
}

pub(super) struct StatusCache {
    name: String,
    state: Arc<Mutex<State>>,
    sender: Sender<Request>,
}

impl StatusCache {
    /// Starts the worker. `make_query` runs on it after COM is initialized and
    /// returns the per-path query (`None` when the status is unknown).
    pub(super) fn spawn<F, Q>(name: &str, make_query: F) -> Self
    where
        F: FnOnce(bool) -> Q + Send + 'static,
        Q: FnMut(&Path) -> Option<SyncStatus>,
    {
        let state = Arc::new(Mutex::new(State {
            entries: LruCache::new(NonZeroUsize::new(16384).unwrap()),
            pending: HashSet::new(),
            busy_since: None,
            stall_reported: false,
        }));
        let (sender, receiver) = bounded::<Request>(256);
        let shared = Arc::clone(&state);
        let thread_name = name.to_owned();
        let result = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let com = crate::infrastructure::windows::ComScope::sta();
                let mut query = make_query(com.is_initialized());
                while let Ok(request) = receiver.recv() {
                    shared.lock().busy_since = Some(Instant::now());
                    let status = query(&request.path);
                    let repaint = {
                        let mut state = shared.lock();
                        state.busy_since = None;
                        if std::mem::take(&mut state.stall_reported) {
                            log::info!("[CloudStatus] {thread_name} worker answered again");
                        }
                        // A one-off read (e.g. a folder export) must not consume
                        // a pending badge update or suppress its UI notification.
                        let ctx = match request.target {
                            Target::Reader(reply) => {
                                let _ = reply.try_send(status);
                                continue;
                            }
                            Target::Badge(ctx) => ctx,
                        };
                        let changed =
                            answer_changes_badge(state.entries.peek(&request.path), status);
                        state.entries.put(
                            request.path.clone(),
                            CachedStatus {
                                status,
                                checked_at: Instant::now(),
                            },
                        );
                        state.pending.remove(&request.path);
                        changed.then_some(ctx)
                    };
                    // An unchanged badge waits for the next frame due anyway.
                    if let Some(ctx) = repaint {
                        ctx.request_repaint();
                    }
                }
            });
        if let Err(error) = result {
            log::warn!("[CloudStatus] Could not start {name} worker: {error}");
        }
        Self {
            name: name.to_owned(),
            state,
            sender,
        }
    }

    /// Returns the last known badge and queues stale/missing results. No Shell
    /// or filesystem calls occur on the calling (UI) thread. Returns `None`
    /// while the worker is stalled.
    pub(super) fn cached(&self, path: &Path, ctx: &egui::Context) -> Option<SyncStatus> {
        let mut state = self.state.lock();
        if is_stalled(state.busy_since, Instant::now()) {
            if !state.stall_reported {
                state.stall_reported = true;
                log::warn!(
                    "[CloudStatus] {} worker stalled for over {}s; using attribute badges until it answers",
                    self.name,
                    STALL_LIMIT.as_secs()
                );
            }
            // Retry later: the stalled call may still return.
            ctx.request_repaint_after(RETRY_INTERVAL);
            return None;
        }
        let cached = state.entries.get(path);
        let status = cached.and_then(|entry| entry.status);
        let age = cached.map(|entry| entry.checked_at.elapsed());
        let stale = age.is_none_or(is_due);
        if stale && !state.pending.contains(path) {
            let request = Request {
                path: path.to_path_buf(),
                target: Target::Badge(ctx.clone()),
            };
            if self.sender.try_send(request).is_ok() {
                state.pending.insert(path.to_path_buf());
            }
        }
        // Polls badges no watcher reports, at the refresh interval rather
        // than every second.
        ctx.request_repaint_after(next_check(age, state.pending.contains(path)));
        status
    }

    /// Workers without a badge (e.g. Miller parents) can ask the same COM
    /// thread for a status before opening a file. Never wait on the UI thread.
    pub(super) fn read_on_worker(&self, path: &Path) -> Option<SyncStatus> {
        {
            let state = self.state.lock();
            if is_stalled(state.busy_since, Instant::now()) {
                return None;
            }
            if let Some(entry) = state.entries.peek(path) {
                if !is_due(entry.checked_at.elapsed()) {
                    return entry.status;
                }
            }
        }
        let (reply, result) = bounded(1);
        self.sender
            .try_send(Request {
                path: path.to_owned(),
                target: Target::Reader(reply),
            })
            .ok()?;
        result.recv_timeout(RETRY_INTERVAL).ok().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_running_past_the_limit_counts_as_stalled() {
        let now = Instant::now();
        assert!(!is_stalled(None, now));
        assert!(!is_stalled(Some(now), now + STALL_LIMIT / 2));
        assert!(is_stalled(Some(now), now + STALL_LIMIT));
    }

    #[test]
    fn metadata_reads_use_the_provider_worker_and_preserve_the_badge_cache() {
        let cache = StatusCache::spawn("status-reader-test", |_| {
            |_: &Path| Some(SyncStatus::CloudOnly)
        });
        let path = Path::new("image.png");
        assert_eq!(cache.read_on_worker(path), Some(SyncStatus::CloudOnly));
        let mut state = cache.state.lock();
        assert!(state.entries.is_empty());
        state.entries.put(
            path.to_owned(),
            CachedStatus {
                status: Some(SyncStatus::Pinned),
                checked_at: Instant::now(),
            },
        );
        drop(state);
        assert_eq!(cache.read_on_worker(path), Some(SyncStatus::Pinned));
    }

    #[test]
    fn only_an_answer_that_changes_the_badge_wakes_the_ui() {
        let entry = |status| CachedStatus {
            status,
            checked_at: Instant::now(),
        };
        let pinned = Some(SyncStatus::Pinned);
        assert!(!answer_changes_badge(None, None));
        assert!(answer_changes_badge(None, pinned));
        assert!(!answer_changes_badge(Some(&entry(pinned)), pinned));
        assert!(answer_changes_badge(
            Some(&entry(pinned)),
            Some(SyncStatus::Syncing)
        ));
        assert!(answer_changes_badge(Some(&entry(pinned)), None));
        assert!(!answer_changes_badge(Some(&entry(None)), None));
    }

    #[test]
    fn the_next_check_waits_for_the_refresh_interval_unless_the_queue_was_full() {
        let second = Duration::from_secs(1);
        assert_eq!(next_check(Some(second), false), REFRESH_INTERVAL - second);
        assert_eq!(next_check(Some(REFRESH_INTERVAL), true), REFRESH_INTERVAL);
        assert_eq!(next_check(None, true), REFRESH_INTERVAL);
        assert_eq!(next_check(None, false), RETRY_INTERVAL);
        assert_eq!(next_check(Some(REFRESH_INTERVAL), false), RETRY_INTERVAL);
    }

    #[test]
    fn a_changed_badge_wakes_a_visible_window_without_focus() {
        use std::sync::atomic::{AtomicBool, Ordering};

        // Side by side with another window: shown, not minimized, not focused.
        let mut input = egui::RawInput::default();
        let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        viewport.focused = Some(false);
        viewport.minimized = Some(false);
        let ctx = egui::Context::default();
        // Idle: no repaint pending before the worker answers.
        for _ in 0..4 {
            let _ = ctx.run_ui(input.clone(), |ui| {
                assert!(!ui
                    .ctx()
                    .input(|input| input.viewport().focused.unwrap_or(true)));
            });
        }
        assert!(!ctx.has_requested_repaint());
        let woken = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&woken);
        ctx.set_request_repaint_callback(move |info| {
            if info.delay.is_zero() {
                flag.store(true, Ordering::SeqCst);
            }
        });

        let cache = StatusCache::spawn("status-cache-test", |_| {
            |_: &Path| Some(SyncStatus::Syncing)
        });
        let path = Path::new("file.txt");
        assert_eq!(cache.cached(path, &ctx), None);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !woken.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(woken.load(Ordering::SeqCst));
        assert_eq!(cache.cached(path, &ctx), Some(SyncStatus::Syncing));
    }

    #[test]
    fn a_wake_that_comes_a_frame_early_finds_its_entry_due() {
        let frame = Duration::from_millis(20);
        let age = Duration::from_millis(1500);
        let woken_at = age + next_check(Some(age), false) - frame;
        assert!(is_due(woken_at));
        // Never a near-zero delay that would spin the UI until the deadline.
        for millis in (0..REFRESH_INTERVAL.as_millis() as u64).step_by(10) {
            let delay = next_check(Some(Duration::from_millis(millis)), false);
            assert!(delay >= REFRESH_WINDOW, "{millis} ms old: {delay:?}");
        }
    }
}
