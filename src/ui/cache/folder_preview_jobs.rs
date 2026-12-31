use super::{CacheManager, FxHashSet};
use std::path::{Path, PathBuf};

pub(super) enum Validation {
    /// Displayed from RAM or SQLite; the source check is still outstanding.
    Pending,
    /// A known change must bypass speculative display on the next load.
    Required,
    /// F5 must reselect the first media item when the new row arrives.
    Rediscover,
    /// Keep the current texture until a scheduled retry or a cover change.
    Unavailable,
    /// Only a successful lookup may release another metadata attempt.
    SourceRetry { failures: u8, waiting: bool },
}

impl CacheManager {
    pub(crate) fn has_folder_preview_state(&self, path: &PathBuf) -> bool {
        self.has_folder_preview(path)
            || self.is_folder_preview_loading(path)
            || self.folder_preview_rgba_cache.contains(path)
            || self.folder_preview_validation.contains(path)
    }

    /// Only the displayed texture can follow a rename. The source identity
    /// and any work already in flight are tied to their original paths.
    pub(crate) fn remap_folder_preview(&mut self, old: &PathBuf, new: &PathBuf) -> bool {
        let revalidate = self.has_folder_preview_state(old) || self.has_folder_preview_state(new);
        let moved = self.folder_preview_cache.pop(old);
        for path in [old, new] {
            self.folder_preview_requests.invalidate(path);
            self.finish_folder_preview_loading(path);
            self.remove_folder_preview_rgba(path);
            self.forget_folder_preview_request_cooldown(path);
        }
        self.mark_folder_preview_validated(old);
        if revalidate {
            self.require_folder_preview_validation(new);
        }
        if let Some(texture) = moved {
            self.folder_preview_cache.put(new.clone(), texture);
            self.detach_folder_preview_cover(new);
            true
        } else {
            // A previous occupant of the destination may have had a preview.
            self.folder_preview_cache.pop(new);
            false
        }
    }

    pub(crate) fn cancel_folder_preview_jobs(&mut self) {
        self.cancel_folder_preview_jobs_except(&FxHashSet::default());
    }

    pub(crate) fn cancel_folder_preview_jobs_except(&mut self, keep: &FxHashSet<PathBuf>) {
        self.folder_preview_requests
            .retain(|path| keep.contains(path));
        // Once a speculative image is displayed it no longer has a loading
        // marker. If its check is cancelled, a full-size texture would prevent
        // the slot from requesting validation when the folder is revisited.
        for (path, state) in self.folder_preview_validation.iter_mut() {
            if !keep.contains(path) {
                self.folder_preview_cache.pop(path);
                self.folder_preview_request_debounce.pop(path);
                if matches!(state, Validation::SourceRetry { .. }) {
                    *state = Validation::Required;
                }
            }
        }
        // Full-size textures can outlive a visit and even their RAM copy.
        // Check them when visible again, without evicting the displayed pixels.
        for (path, texture) in self.folder_preview_cache.iter_mut() {
            if !keep.contains(path) {
                texture.recheck = true;
                self.folder_preview_request_debounce.pop(path);
            }
        }
        if keep.is_empty() {
            self.clear_folder_preview_inflight_state();
            return;
        }
        self.folder_preview_loading.retain(|path| {
            if keep.contains(path) {
                return true;
            }
            self.folder_preview_loading_started.pop(path);
            self.folder_preview_request_debounce.pop(path);
            false
        });
    }

    pub fn folder_preview_requires_validation(&self, path: &Path) -> bool {
        !matches!(
            self.folder_preview_validation.peek(path),
            None | Some(Validation::Pending)
        )
    }

    pub(crate) fn waiting_for_folder_preview_source(&self, path: &Path) -> bool {
        matches!(
            self.folder_preview_validation.peek(path),
            Some(Validation::SourceRetry { waiting: true, .. })
        )
    }

    /// Unlike extraction failures, a failed metadata read has no timestamp
    /// for the worker's per-version retry budget. Bound it here per visit.
    pub(crate) fn retry_missing_folder_preview_source(&mut self, path: &Path) -> bool {
        let failures = match self.folder_preview_validation.peek(path) {
            Some(Validation::SourceRetry { failures, .. }) => failures.saturating_add(1),
            Some(Validation::Rediscover) => return false,
            _ => 1,
        };
        self.folder_preview_validation.put(
            path.to_path_buf(),
            Validation::SourceRetry {
                failures,
                waiting: true,
            },
        );
        failures <= 3
    }

    pub(crate) fn resume_folder_preview_source(&mut self, path: &Path) {
        if let Some(Validation::SourceRetry { waiting, .. }) =
            self.folder_preview_validation.peek_mut(path)
        {
            if *waiting {
                *waiting = false;
                self.folder_preview_request_debounce.pop(path);
                if let Some(texture) = self.folder_preview_cache.peek_mut(path) {
                    texture.recheck = true;
                }
            }
        }
    }

    pub(crate) fn rediscover_cover_on_reload(&mut self, path: PathBuf) {
        self.folder_preview_validation
            .put(path, Validation::Rediscover);
    }

    pub(crate) fn take_cover_rediscovery(&mut self, path: &Path) -> bool {
        if let Some(state @ Validation::Rediscover) = self.folder_preview_validation.peek_mut(path)
        {
            *state = Validation::Required;
            return true;
        }
        false
    }

    pub(crate) fn mark_folder_preview_unavailable(&mut self, path: &Path) {
        self.folder_preview_validation
            .put(path.to_path_buf(), Validation::Unavailable);
    }

    pub(crate) fn mark_folder_preview_pending(&mut self, path: &Path) {
        self.folder_preview_validation
            .get_or_insert(path.to_path_buf(), || Validation::Pending);
    }

    pub fn mark_folder_preview_validated(&mut self, path: &Path) {
        self.folder_preview_validation.pop(path);
    }

    pub fn require_folder_preview_validation(&mut self, path: &Path) {
        // A late thumbnail notification can invalidate the old listing
        // while F5 is still waiting for the replacement row.
        if !matches!(
            self.folder_preview_validation.peek(path),
            Some(Validation::Rediscover)
        ) {
            self.folder_preview_validation
                .put(path.to_path_buf(), Validation::Required);
        }
        self.folder_preview_requests.invalidate(path);
    }
}
