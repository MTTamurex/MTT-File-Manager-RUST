use super::FolderSizeState;
use crate::domain::file_tag::normalize_tag_path_key;
use mtt_search_protocol::{MAX_CHECK_PATHS, PATH_MODIFICATION_RETENTION_SECS};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Kept under the service's retention so a probe never asks about a window
/// the service may already have forgotten (it would answer "unchanged").
const RETENTION_MARGIN: Duration = Duration::from_secs(10);
/// A folder whose contents keep changing in the background is measured again
/// for such changes at most this often; the first change after a quiet
/// period is measured at once. A later change is not lost meanwhile: the
/// probe keeps reporting it until the folder is due.
const BACKGROUND_REFRESH_MIN_INTERVAL: Duration = Duration::from_secs(15);

fn probe_window() -> Duration {
    Duration::from_secs(PATH_MODIFICATION_RETENTION_SECS.into()) - RETENTION_MARGIN
}

#[derive(Clone, Copy, Debug)]
pub struct DisplayFolderSize {
    pub size: u64,
    /// Changes up to this moment are known to be counted: advanced by probes
    /// that found the folder unchanged.
    pub checked_at: Instant,
    /// When a change found in the background last had the size measured
    /// again. Kept across measurements: it paces such refreshes.
    pub background_refreshed_at: Option<Instant>,
}

#[derive(Debug)]
pub struct PendingContentProbe {
    pub path: PathBuf,
    pub paths: Vec<PathBuf>,
    pub started: Instant,
}

impl FolderSizeState {
    pub fn prepare_content_probe(
        &self,
        current: &Path,
        now: Instant,
    ) -> Option<(PendingContentProbe, u32)> {
        if self.content_probe_pending.is_some() {
            return None;
        }
        // Folders being measured are left out: their new size resets their
        // watermark. Older watermarks first, so that a listing with more
        // folders than one request may name is covered over several probes.
        let mut candidates: Vec<(Instant, PathBuf)> = self
            .settled_probe_paths(current)
            .filter(|(checked_at, _)| now.saturating_duration_since(*checked_at) <= probe_window())
            .collect();
        candidates.sort_by_key(|(checked_at, _)| *checked_at);
        candidates.truncate(MAX_CHECK_PATHS);
        let oldest = candidates.first()?.0;
        let threshold = now
            .saturating_duration_since(oldest)
            .as_secs()
            .saturating_add(2)
            .clamp(5, u32::MAX as u64) as u32;
        Some((
            PendingContentProbe {
                path: current.to_path_buf(),
                paths: candidates.into_iter().map(|(_, path)| path).collect(),
                started: now,
            },
            threshold,
        ))
    }

    /// Settled sizes in this listing whose last check is older than the
    /// service remembers changes: no probe can vouch for them, so they are
    /// measured again. Each is returned once: invalidating it unsettles it.
    pub fn unverifiable_sizes(&self, current: &Path, now: Instant) -> Vec<PathBuf> {
        self.settled_probe_paths(current)
            .filter(|(checked_at, _)| now.saturating_duration_since(*checked_at) > probe_window())
            .map(|(_, path)| path)
            .collect()
    }

    /// Acknowledges the probe for `path`, or returns `None` when it is not the
    /// pending one. Returns the `changed` folders to refresh now. A changed
    /// folder refreshed for a background change less than
    /// `BACKGROUND_REFRESH_MIN_INTERVAL` ago, or being measured, waits: its
    /// watermark stays, so the next probe reports the same change again.
    pub fn finish_content_probe(
        &mut self,
        path: &Path,
        succeeded: bool,
        changed: &[PathBuf],
        now: Instant,
    ) -> Option<Vec<PathBuf>> {
        if self
            .content_probe_pending
            .as_ref()
            .map(|p| p.path.as_path())
            != Some(path)
        {
            return None;
        }
        let pending = self.content_probe_pending.take().unwrap();
        let mut due = Vec::new();
        if !succeeded {
            return Some(due);
        }
        for path in pending.paths {
            let is_changed = changed.contains(&path);
            let refresh = is_changed && self.background_refresh_due(&path, now);
            if is_changed && !refresh {
                continue;
            }
            if let Some(value) = self.display_size_cache.peek_mut(&path) {
                // Do not regress a newer completed measurement, or extend
                // past the query's start while the worker was delayed.
                value.checked_at = value.checked_at.max(pending.started);
                if refresh {
                    value.background_refreshed_at = Some(now);
                }
            }
            if refresh {
                due.push(path);
            }
        }
        Some(due)
    }

    /// The folder's size is settled and was not refreshed for a background
    /// change in the last `BACKGROUND_REFRESH_MIN_INTERVAL`.
    pub(crate) fn background_refresh_due(&self, path: &PathBuf, now: Instant) -> bool {
        self.batch_cache.contains(path)
            && self.display_size_cache.peek(path).is_some_and(|value| {
                value.background_refreshed_at.is_none_or(|at| {
                    now.saturating_duration_since(at) >= BACKGROUND_REFRESH_MIN_INTERVAL
                })
            })
    }

    /// Whether an ancestor of a changed folder is to be invalidated now, and
    /// if so records the refresh. It waits while being measured (the result
    /// is checked from its request time) or when refreshed for a background
    /// change moments ago (its watermark stays, so the probe that lists it
    /// finds the change). Any other cached value, even one only the panel
    /// still holds, is invalidated as before.
    pub(crate) fn begin_ancestor_refresh(&mut self, path: &PathBuf, now: Instant) -> bool {
        if self.loading.contains(path)
            || self.is_batch_request_in_flight(path)
            || (self.batch_cache.contains(path) && !self.background_refresh_due(path, now))
        {
            return false;
        }
        if let Some(value) = self.display_size_cache.peek_mut(path) {
            value.background_refreshed_at = Some(now);
        }
        true
    }

    /// Listed folders (and `current` itself) with a settled size, with their
    /// watermark.
    fn settled_probe_paths<'a>(
        &'a self,
        current: &Path,
    ) -> impl Iterator<Item = (Instant, PathBuf)> + 'a {
        self.content_probe_paths(current)
            .into_iter()
            .filter(|path| self.batch_cache.contains(path))
            .filter_map(|path| {
                let checked_at = self.display_size_cache.peek(&path)?.checked_at;
                Some((checked_at, path))
            })
    }

    /// Monitor only known displayed sizes in this listing (or its details panel).
    /// The display LRU bounds the query; no directory enumeration is needed.
    pub fn content_probe_paths(&self, current: &Path) -> Vec<PathBuf> {
        let key = normalize_tag_path_key(current);
        self.display_size_cache
            .iter()
            .filter_map(|(path, _)| {
                let in_listing = path
                    .parent()
                    .is_some_and(|parent| normalize_tag_path_key(parent) == key);
                ((in_listing || normalize_tag_path_key(path) == key)
                    && !self.delete_activity.affects(path))
                .then(|| path.clone())
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
