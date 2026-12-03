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

struct Request {
    path: PathBuf,
    ctx: egui::Context,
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
                    {
                        let mut state = shared.lock();
                        state.busy_since = None;
                        if std::mem::take(&mut state.stall_reported) {
                            log::info!("[CloudStatus] {thread_name} worker answered again");
                        }
                        state.entries.put(
                            request.path.clone(),
                            CachedStatus {
                                status,
                                checked_at: Instant::now(),
                            },
                        );
                        state.pending.remove(&request.path);
                    }
                    request.ctx.request_repaint();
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
            ctx.request_repaint_after(Duration::from_secs(1));
            return None;
        }
        let cached = state.entries.get(path);
        let status = cached.and_then(|entry| entry.status);
        let stale = cached.is_none_or(|entry| entry.checked_at.elapsed() >= REFRESH_INTERVAL);
        if stale && !state.pending.contains(path) {
            let request = Request {
                path: path.to_path_buf(),
                ctx: ctx.clone(),
            };
            if self.sender.try_send(request).is_ok() {
                state.pending.insert(path.to_path_buf());
            }
        }
        // Also covers a temporarily full queue and changes not reported by a watcher.
        ctx.request_repaint_after(Duration::from_secs(1));
        status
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
}
