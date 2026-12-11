//! Thumbnail loading requests
//!
//! This module handles requests for generating thumbnails and folder previews.

use crate::app::state::ImageViewerApp;
use crate::domain::thumbnail::ThumbnailData;
use crate::workers::thumbnail::ThumbnailPriority;
use std::path::{Path, PathBuf};

impl ImageViewerApp {
    pub(crate) fn bump_thumbnail_request_epoch(&mut self, path: &Path) -> u64 {
        let epoch = self
            .thumbnail_request_epochs
            .entry(path.to_path_buf())
            .or_insert(0);
        *epoch = epoch.wrapping_add(1).max(1);
        *epoch
    }

    pub(crate) fn folder_preview_cover_for_known_item(
        &self,
        path: &Path,
    ) -> Option<Option<PathBuf>> {
        self.items
            .iter()
            .find(|item| item.is_dir && !item.is_archive() && item.path.as_path() == path)
            .or_else(|| {
                self.all_items
                    .iter()
                    .find(|item| item.is_dir && !item.is_archive() && item.path.as_path() == path)
            })
            .map(|item| item.folder_cover.clone())
    }

    pub fn request_thumbnail_load(&mut self, path: PathBuf, size_px: u32) {
        self.request_thumbnail_load_internal(
            path,
            size_px,
            None,
            ThumbnailPriority::Interactive,
            0,
        );
    }

    pub fn request_thumbnail_load_with_modified(
        &mut self,
        path: PathBuf,
        size_px: u32,
        modified: u64,
    ) {
        self.request_thumbnail_load_internal(
            path,
            size_px,
            None,
            ThumbnailPriority::Interactive,
            modified,
        );
    }

    pub fn request_thumbnail_load_with_index(
        &mut self,
        path: PathBuf,
        size_px: u32,
        directory_index: usize,
    ) {
        self.request_thumbnail_load_internal(
            path,
            size_px,
            Some(directory_index),
            ThumbnailPriority::Interactive,
            0,
        );
    }

    pub fn request_thumbnail_load_with_index_and_modified(
        &mut self,
        path: PathBuf,
        size_px: u32,
        directory_index: usize,
        modified: u64,
    ) {
        self.request_thumbnail_load_internal(
            path,
            size_px,
            Some(directory_index),
            ThumbnailPriority::Interactive,
            modified,
        );
    }

    pub fn request_thumbnail_prefetch(&mut self, path: PathBuf, size_px: u32) {
        self.request_thumbnail_load_internal(path, size_px, None, ThumbnailPriority::Prefetch, 0);
    }

    pub fn request_thumbnail_prefetch_with_index(
        &mut self,
        path: PathBuf,
        size_px: u32,
        directory_index: usize,
    ) {
        self.request_thumbnail_load_internal(
            path,
            size_px,
            Some(directory_index),
            ThumbnailPriority::Prefetch,
            0,
        );
    }

    pub fn request_thumbnail_prefetch_with_index_and_modified(
        &mut self,
        path: PathBuf,
        size_px: u32,
        directory_index: usize,
        modified: u64,
    ) {
        self.request_thumbnail_load_internal(
            path,
            size_px,
            Some(directory_index),
            ThumbnailPriority::Prefetch,
            modified,
        );
    }

    fn request_thumbnail_load_internal(
        &mut self,
        path: PathBuf,
        size_px: u32,
        directory_index: Option<usize>,
        priority: ThumbnailPriority,
        modified: u64,
    ) {
        // Switched-off thumbnails are neither extracted nor read back until
        // the user turns them on again.
        if !self.show_thumbnails {
            // Callers mark the path as loading before dispatching.
            self.cache_manager.finish_loading(&path);
            return;
        }
        self.cache_manager.thumbnail_trace.record_request(&path);

        let effective_size_px = self.effective_thumbnail_request_size_px(size_px);

        let effective_gen = self.generation;
        let effective_priority = priority;
        let request_epoch = self
            .thumbnail_request_epochs
            .get(&path)
            .copied()
            .unwrap_or(0);

        let desired_bucket =
            crate::workers::thumbnail::processing::get_bucket_size(effective_size_px);

        // Skip files pending deletion to avoid wasteful extraction
        if self
            .file_operation_state
            .pending_deletions
            .contains_key(&path)
        {
            self.cache_manager.thumbnail_trace.record_pending_deletion();
            // The caller (file_slot/list_view) inserted this path into
            // loading_set before dispatching. Remove it so the slot guard
            // does not see is_loading=true for the whole lifetime of the
            // pending-deletion marker, which would permanently block the
            // thumbnail for the path.
            self.cache_manager.finish_loading(&path);
            return;
        }

        // Caller-side dedup signals — these reflect requests issued for paths
        // that are already in flight either at the worker side or pending GPU
        // upload. They should never be hot in idle.
        if self.cache_manager.loading_set.contains(&path) {
            self.cache_manager.thumbnail_trace.record_dup_loading();
        }
        if self.cache_manager.pending_upload_set.contains(&path) {
            self.cache_manager.thumbnail_trace.record_dup_pending();
        }

        // Per-path cooldown — defends against render-loop thrash when a freshly
        // uploaded thumbnail texture is somehow popped from the LRU between
        // frames (e.g. visible LRU rotation, generation-mismatch discards,
        // pending-queue evictions). Without this, the slot re-requests every
        // frame, the worker re-extracts, and each `ctx.load_texture` upload
        // accumulates GPU staging memory the OS releases more slowly than we
        // allocate it — producing a steady working-set leak even when the
        // texture cache cap is technically large enough to hold every visible
        // path. Mirrors the same fix applied to folder previews.
        //
        // EXCEPTION: allow bucket upgrades to bypass the throttle. A detail-panel
        // request for 512 px should not be blocked just because a 64 px list
        // request was dispatched moments ago.
        let is_bucket_upgrade = self
            .cache_manager
            .attempted_thumbnail_bucket_for(&path)
            .is_some_and(|previous| desired_bucket > previous);

        if !is_bucket_upgrade && self.cache_manager.should_throttle_thumbnail_request(&path) {
            // Caller (file_slot/list_view) inserted into loading_set BEFORE
            // queueing the deferred action. Remove it so the next frame's
            // slot guard does not see is_loading=true forever.
            self.cache_manager.finish_loading(&path);
            return;
        }

        // PERFORMANCE: Check RAM cache first before sending to worker
        // This avoids disk I/O entirely if the RGBA data is already in RAM
        if let Some((rgba_data, width, height)) = self
            .cache_manager
            .get_rgba_data(&path)
            .map(|(d, w, h)| (std::sync::Arc::clone(d), *w, *h))
        {
            let cached_max_dim = width.max(height);

            // Only reuse the RAM cache when it meets or exceeds the requested
            // size: a lower-resolution copy must not silently replace the
            // requested bucket (the tile would stay soft until the texture is
            // evicted and re-requested).
            if cached_max_dim >= effective_size_px {
                let pending_bytes = self.pending_thumbnail_rgba_bytes();
                let visible_paths = self.visible_grid_paths_snapshot();
                let pending_bytes = self
                    .trim_pending_thumbnail_uploads_to_limit(pending_bytes, visible_paths.as_ref());
                let pending_limit = self.current_pending_thumbnail_upload_limit();
                let pending_byte_limit = self.current_pending_thumbnail_upload_byte_limit();
                if self.pending_thumbnails.len() >= pending_limit
                    || pending_bytes.saturating_add(rgba_data.len()) > pending_byte_limit
                {
                    self.cache_manager.finish_loading(&path);
                    self.ui_ctx.request_repaint();
                    return;
                }

                self.cache_manager
                    .note_attempted_thumbnail_bucket(&path, desired_bucket);
                self.cache_manager.thumbnail_trace.record_ram_cache_hit();
                // Data is in RAM cache - add directly to pending_thumbnails for GPU upload
                // No disk I/O needed!
                //
                // FIX: Remove from loading_set since we won't go through the worker channel.
                // The caller (file_slot/list_view) inserts into loading_set before calling us.
                // Without this, loading_set leaks entries on every RAM-cache hit, eventually
                // reaching the 200-entry cap and blocking ALL new thumbnail loads.
                self.cache_manager.finish_loading(&path);
                self.cache_manager.start_pending_upload(path.clone());
                self.cache_manager.note_thumbnail_request_sent(&path);
                self.pending_thumbnails.push_back(ThumbnailData {
                    path,
                    image_data: std::sync::Arc::clone(&rgba_data),
                    width,
                    height,
                    generation: effective_gen,
                    request_epoch,
                    priority: effective_priority,
                    not_found: false,
                    premultiplied: true, // RAM cache stores worker-premultiplied data
                });
                return;
            }
        }

        // REMOVED: Lazy loading that prevented video thumbnail generation
        // Now all thumbnails are loaded, but with intelligent prioritization

        // Not in RAM cache - send to worker (will read from disk cache or generate)
        self.cache_manager
            .note_attempted_thumbnail_bucket(&path, desired_bucket);
        self.cache_manager.thumbnail_trace.record_worker_dispatch();
        self.cache_manager.note_thumbnail_request_sent(&path);
        if let Some(index) = directory_index {
            self.thumbnail_queue.push_with_index_and_epoch(
                path,
                effective_gen,
                effective_size_px,
                effective_priority,
                Some(index),
                modified,
                request_epoch,
            );
        } else {
            self.thumbnail_queue.push_with_epoch(
                path,
                effective_gen,
                effective_size_px,
                effective_priority,
                modified,
                request_epoch,
            );
        }
    }

    pub fn request_folder_preview_load(&mut self, path: PathBuf) {
        self.request_folder_preview_load_with_size(
            path,
            self.effective_folder_preview_request_size_px(),
        );
    }

    pub(crate) fn request_folder_preview_load_with_size(&mut self, path: PathBuf, size_px: u32) {
        // Switched-off folder previews are not composed until turned on again.
        if !self.show_folder_previews {
            return;
        }
        self.cache_manager.folder_preview_trace.record_request();
        self.cache_manager
            .folder_preview_trace
            .record_request_path(&path);

        let cover_path = match self.folder_preview_cover_for_known_item(&path) {
            Some(Some(cover_path)) => Some(cover_path),
            Some(None) => return,
            None => None,
        };

        let desired_bucket = crate::workers::thumbnail::processing::get_bucket_size(size_px);
        let is_bucket_upgrade = self
            .cache_manager
            .folder_preview_cache
            .peek(&path)
            .is_some_and(|texture| {
                let size = texture.size();
                (size[0].max(size[1]) as u32) < desired_bucket
            });

        // Already in flight: dedup without poisoning the debounce timestamp.
        if self.cache_manager.is_folder_preview_loading(&path) {
            self.cache_manager
                .folder_preview_trace
                .record_duplicate_skip();
            return;
        }

        // Per-path cooldown — defends against render-loop thrash when the LRU
        // cap is smaller than the directory's folder set. Without this, an
        // evicted preview is re-requested every frame and each upload leaks
        // GPU staging memory.
        if !is_bucket_upgrade
            && self
                .cache_manager
                .should_throttle_folder_preview_request(&path)
        {
            self.cache_manager
                .folder_preview_trace
                .record_debounce_skip();
            return;
        }

        if !self
            .cache_manager
            .start_folder_preview_loading(path.clone())
        {
            // Loading-set rejection (full or duplicate). Don't poison the
            // cooldown — the renderer must be able to retry next frame.
            return;
        }

        // Retained pixels can be displayed before background source validation.
        let cached_preview = self.cache_manager.get_folder_preview_rgba(&path).cloned();
        let require_validation = self.cache_manager.folder_preview_requires_validation(&path);
        let request = crate::workers::folder_preview_worker::FolderPreviewRequest::new(
            path.clone(),
            size_px,
            cover_path,
        )
        .with_validity(self.cache_manager.folder_preview_requests.begin(&path))
        .with_cached_preview(cached_preview)
        .require_validation(require_validation);
        match self.folder_preview_sender.try_send(request) {
            Ok(()) => {
                // Only NOW the request is committed to the worker pipeline —
                // record the cooldown to suppress redundant per-frame requests
                // until the upload completes (or the cooldown window expires).
                self.cache_manager.note_folder_preview_request_sent(&path);
            }
            Err(err) => {
                let request = err.into_inner();
                self.cache_manager
                    .finish_folder_preview_loading(&request.path);
                // Channel full — leave the cooldown untouched so the next
                // frame can retry as soon as a worker drains the queue.
            }
        }
    }

    pub fn request_folder_preview_refresh_preserving_current(&mut self, path: PathBuf) {
        if !self.show_folder_previews {
            return;
        }
        self.cache_manager.folder_preview_trace.record_request();
        self.cache_manager
            .folder_preview_trace
            .record_request_path(&path);

        let cover_path = match self.folder_preview_cover_for_known_item(&path) {
            Some(Some(cover_path)) => Some(cover_path),
            Some(None) => return,
            None => None,
        };

        if self.cache_manager.is_folder_preview_loading(&path) {
            self.suppress_next_folder_preview_invalidation.insert(path);
            return;
        }

        if !self
            .cache_manager
            .start_folder_preview_loading(path.clone())
        {
            return;
        }

        // Cancel speculative/background results before an explicit refresh,
        // without dropping the texture currently shown to the user.
        self.cache_manager.require_folder_preview_validation(&path);
        self.pending_folder_preview_replace.insert(path.clone());
        self.suppress_next_folder_preview_invalidation
            .insert(path.clone());

        let request = crate::workers::folder_preview_worker::FolderPreviewRequest::new(
            path.clone(),
            self.effective_folder_preview_request_size_px(),
            cover_path,
        )
        .require_validation(true)
        .with_validity(self.cache_manager.folder_preview_requests.begin(&path));
        match self.folder_preview_sender.try_send(request) {
            Ok(()) => {
                self.cache_manager.note_folder_preview_request_sent(&path);
            }
            Err(err) => {
                let request = err.into_inner();
                self.pending_folder_preview_replace.remove(&request.path);
                self.suppress_next_folder_preview_invalidation
                    .remove(&request.path);
                self.cache_manager
                    .finish_folder_preview_loading(&request.path);
            }
        }
    }

    pub fn request_icon_load(
        &mut self,
        path: PathBuf,
        icon_size: crate::domain::file_entry::IconSize,
    ) -> crate::app::state::IconRequestOutcome {
        use crate::app::state::IconRequestOutcome;

        if self.loading_icons.contains(&path, icon_size) {
            return IconRequestOutcome::Skipped;
        }

        let effective_gen = self.generation;
        self.next_icon_request_id = self.next_icon_request_id.wrapping_add(1).max(1);
        let request_id = self.next_icon_request_id;

        // Dedup by extension: if another file with the same extension is already
        // being loaded, skip.  Once that result arrives, extension_cache is
        // populated and ALL files with that extension get the icon immediately.
        // Only applies to non-unique-icon extensions.
        let mut inserted_extension: Option<String> = None;
        if let Some(ext) = path.extension() {
            let ext_lower = ext.to_string_lossy().to_lowercase();
            if !crate::infrastructure::windows::icons::is_per_file_icon_ext(&ext_lower) {
                let load_ext =
                    crate::infrastructure::windows::icons::canonical_icon_ext(&ext_lower);
                let size_suffix = match icon_size {
                    crate::domain::file_entry::IconSize::Small => "Small",
                    crate::domain::file_entry::IconSize::Large => "Large",
                    crate::domain::file_entry::IconSize::Jumbo => "Jumbo",
                };
                let load_key = format!("{}_{}", load_ext, size_suffix);
                if self.loading_extensions.contains_key(&load_key) {
                    return IconRequestOutcome::Skipped;
                }
                const EXTENSION_FAILURE_COOLDOWN: std::time::Duration =
                    std::time::Duration::from_secs(5);
                if let Some(failed_at) = self.failed_extensions.peek(&load_key).copied() {
                    if failed_at.elapsed() < EXTENSION_FAILURE_COOLDOWN {
                        return IconRequestOutcome::Skipped;
                    }
                    self.failed_extensions.pop(&load_key);
                }
                self.loading_extensions.insert(load_key.clone(), request_id);
                inserted_extension = Some(load_key);
            }
        }

        self.loading_icons
            .insert(path.clone(), icon_size, request_id);
        if self
            .icon_req_sender
            .try_send((path.clone(), effective_gen, icon_size, request_id))
            .is_err()
        {
            // Revert BOTH markers on send failure so the request can be retried
            // instead of being permanently deduped by a stuck extension marker.
            self.loading_icons.remove(&path, icon_size, request_id);
            if let Some(ext_key) = inserted_extension {
                if self.loading_extensions.get(&ext_key) == Some(&request_id) {
                    self.loading_extensions.remove(&ext_key);
                }
            }
            return IconRequestOutcome::Backpressured;
        }
        IconRequestOutcome::Enqueued
    }
}

#[cfg(test)]
mod tests {}
