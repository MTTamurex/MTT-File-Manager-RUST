//! Thumbnail loading requests
//!
//! This module handles requests for generating thumbnails and folder previews.

use crate::app::state::ImageViewerApp;
use crate::domain::thumbnail::ThumbnailData;
use crate::workers::thumbnail::ThumbnailPriority;
use std::path::{Path, PathBuf};

mod cached_upload;
mod cancellation;
mod folder_cover;
pub(super) mod icons;
pub(super) mod pending;
mod refresh;

impl ImageViewerApp {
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

    /// The UI cooldown starts at dispatch. A slow worker can report a
    /// temporary failure after it expires, with a later deadline of its own.
    pub(super) fn defer_thumbnail_request(
        &self,
        path: &Path,
        bucket: u32,
        priority: ThumbnailPriority,
    ) -> bool {
        let cooldown = self
            .cache_manager
            .thumbnail_retry_after(path, bucket)
            .unwrap_or_default();
        match crate::workers::thumbnail::retry_wakeup(path, cooldown) {
            None => true, // The active-write retry worker owns this request.
            Some(wait) if wait.is_zero() => false,
            Some(wait) => {
                if matches!(priority, ThumbnailPriority::Interactive) {
                    crate::ui::app_impl::request_after_delay(&self.ui_ctx, wait);
                }
                true
            }
        }
    }

    fn request_thumbnail_load_internal(
        &mut self,
        path: PathBuf,
        size_px: u32,
        directory_index: Option<usize>,
        priority: ThumbnailPriority,
        modified: u64,
    ) {
        // A direct retry can arrive while the renderer's request is in flight.
        // Only an undelivered reservation belongs to the caller of this method.
        if self.cache_manager.loading_set.id(&path).is_some() {
            self.cache_manager.thumbnail_trace.record_dup_loading();
            return;
        }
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

        if let Some(queued) =
            pending::find(&self.cache_manager, &mut self.pending_thumbnails, &path)
        {
            self.cache_manager.thumbnail_trace.record_dup_pending();
            if pending::reuse(
                queued,
                request_epoch,
                effective_gen,
                self.thumbnail_generation_gate.visible_generations(),
                desired_bucket,
                effective_priority,
            ) {
                self.cache_manager.finish_loading(&path);
                return;
            }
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
        if self.defer_thumbnail_request(&path, desired_bucket, priority) {
            // Caller (file_slot/list_view) inserted into loading_set BEFORE
            // queueing the deferred action. Remove it so the next frame's
            // slot guard does not see is_loading=true forever.
            self.cache_manager.finish_loading(&path);
            return;
        }

        if let Some(data) = self.ram_thumbnail(&path, effective_size_px, effective_priority) {
            self.queue_cached_thumbnail_upload(data, desired_bucket);
            return;
        }

        // Not in RAM cache - send to worker (will read from disk cache or generate)
        self.cache_manager
            .commit_thumbnail_request(&path, desired_bucket);
        self.cache_manager.thumbnail_trace.record_worker_dispatch();
        let load_id = self.cache_manager.loading_set.dispatch(&path);
        self.thumbnail_queue.push_for_view(
            path,
            effective_gen,
            effective_size_px,
            effective_priority,
            directory_index,
            modified,
            request_epoch,
            load_id,
        );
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

        let desired_bucket = crate::workers::thumbnail::processing::get_bucket_size(size_px);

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
        if let Some(wait) = self
            .cache_manager
            .folder_preview_wait(&path, desired_bucket)
        {
            self.cache_manager
                .folder_preview_trace
                .record_debounce_skip();
            if let crate::ui::cache::FolderPreviewWait::Cooldown(delay) = wait {
                crate::ui::app_impl::request_after_delay(&self.ui_ctx, delay);
            }
            return;
        }

        // Duplicate and throttled requests need no listing scan.
        let cover_path = match self.folder_preview_listing(&path).cover {
            Some(Some(cover_path)) => Some(cover_path.to_path_buf()),
            Some(None) => return,
            None => None,
        };
        let _ = self.queue_folder_preview(&path, size_px, cover_path);
    }

    pub fn request_folder_preview_refresh_preserving_current(&mut self, path: PathBuf) {
        if !self.show_folder_previews {
            return;
        }
        self.cache_manager.folder_preview_trace.record_request();
        self.cache_manager
            .folder_preview_trace
            .record_request_path(&path);

        let cover_path = match self.folder_preview_listing(&path).cover {
            Some(Some(cover_path)) => Some(cover_path.to_path_buf()),
            Some(None) => {
                // A resolver is about to run. A retained full-size texture
                // would otherwise suppress the first load for its new hint.
                self.cache_manager.invalidate_folder_preview(&path);
                return;
            }
            None => None,
        };

        // A change can arrive during an ordinary load. Supersede that job
        // even when the resolver is going to return the same cover path.
        self.cache_manager
            .invalidate_folder_preview_preserving_texture(&path);
        let bucket = self.current_folder_preview_bucket_size();
        match self.queue_folder_preview(&path, bucket, cover_path) {
            Ok(()) => {
                self.suppress_next_folder_preview_invalidation.insert(path);
            }
            Err(err) => {
                self.suppress_next_folder_preview_invalidation.remove(&path);
                if err.is_full() {
                    self.retry_folder_cover_refresh(&path);
                }
            }
        }
    }
}
