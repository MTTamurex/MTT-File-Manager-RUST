//! Detail-panel thumbnail recovery, independent of list/grid visibility.

use crate::app::state::ImageViewerApp;
use crate::domain::file_entry::FileEntry;
use crate::infrastructure::diagnostic_logger::{diag_info, field_u64};
use crate::ui::preview_panel::ts_preview::{self, Status as TsStatus};
use crate::workers::thumbnail::ThumbnailPriority;
use eframe::egui;
use std::task::Poll;

fn best_effort_texture_available(
    texture: Option<&egui::TextureHandle>,
    attempted_bucket: Option<u32>,
    required_bucket: u32,
) -> bool {
    // Bucket history survives LRU eviction; it is not proof a texture remains.
    texture.is_some() && attempted_bucket.is_some_and(|bucket| bucket >= required_bucket)
}

impl ImageViewerApp {
    pub fn ensure_detail_panel_thumbnail_for_file(&mut self, file: &FileEntry) {
        let ts_status = ts_preview::classify(&self.ui_ctx, file);
        if !self.show_thumbnails
            || !ts_preview::allows_thumbnail(file, ts_status)
            || self.cache_manager.is_failed(&file.path)
        {
            return;
        }

        let path = file.path.clone();
        let modified = file.modified;
        let size = crate::domain::thumbnail::detail_preview_size(&path);
        let effective_req_size = self.effective_thumbnail_request_size_px(size);
        let required_preview_bucket =
            crate::workers::thumbnail::processing::get_bucket_size(effective_req_size);
        let attempted_bucket = self.cache_manager.attempted_thumbnail_bucket_for(&path);
        let tex_in_cache = self.cache_manager.texture_cache.peek(&path);
        let has_required_texture = tex_in_cache.as_ref().is_some_and(|tex| {
            let tex_size = tex.size();
            (tex_size[0].max(tex_size[1]) as u32) >= size
        });
        let best_effort_available =
            best_effort_texture_available(tex_in_cache, attempted_bucket, required_preview_bucket);

        // Some sources cannot produce a thumbnail as large as requested. Accept
        // the cached result after the quality upgrade, without repeatedly loading it.
        let request_in_flight =
            self.cache_manager.is_loading(&path) || self.cache_manager.is_pending_upload(&path);
        let promote_best_effort = best_effort_available && !request_in_flight;

        if let Some(tex) = tex_in_cache {
            if self
                .selected_file
                .as_ref()
                .is_some_and(|selected| selected.path == path)
                && (has_required_texture || promote_best_effort)
            {
                self.selected_thumbnail = Some(tex.clone());
            }
        }

        if !has_required_texture {
            if request_in_flight {
                // Keep selected media ahead of list/grid prefetch requests.
                if let Some(load_id) = self
                    .cache_manager
                    .loading_set
                    .id(&path)
                    .filter(|_| !self.cache_manager.is_pending_upload(&path))
                {
                    let effective_gen = self.generation;
                    let request_epoch = self
                        .thumbnail_request_epochs
                        .get(&path)
                        .copied()
                        .unwrap_or(0);
                    if self.thumbnail_queue.promote_request(
                        &path,
                        effective_gen,
                        effective_req_size,
                        0,
                        modified,
                        request_epoch,
                        Some(load_id),
                    ) && attempted_bucket
                        .is_none_or(|previous| previous < required_preview_bucket)
                    {
                        self.cache_manager
                            .commit_thumbnail_request(&path, required_preview_bucket);
                    }
                }
            } else if best_effort_available {
                if !self.cache_manager.best_effort_notified.contains(&path) {
                    self.cache_manager.best_effort_notified.insert(path.clone());
                    diag_info(
                        "preview_thumbnail",
                        "best_effort_accepted",
                        &[
                            field_u64("logical_req_size", size as u64),
                            field_u64("effective_req_size", effective_req_size as u64),
                            field_u64("attempted_bucket", attempted_bucket.unwrap_or(0) as u64),
                            field_u64("required_bucket", required_preview_bucket as u64),
                        ],
                    );
                }
            } else {
                if let Some(status) = ts_status {
                    if self.try_cached_ts_thumbnail(file, status, required_preview_bucket) {
                        return;
                    }
                }
                self.cache_manager.loading_set.insert(path.clone());
                self.request_thumbnail_load_with_index_and_modified(path, size, 0, modified);
                // A quick tab round-trip can hit the request cooldown. Retry
                // after it expires even if the user stops moving the pointer.
                self.ui_ctx
                    .request_repaint_after(crate::ui::cache::THUMBNAIL_REQUEST_COOLDOWN);
            }
        }
    }

    /// A miss can proceed to the normal source reader only for confirmed video.
    fn try_cached_ts_thumbnail(&mut self, file: &FileEntry, status: TsStatus, bucket: u32) -> bool {
        if self
            .file_operation_state
            .pending_deletions
            .contains_key(&file.path)
        {
            return true;
        }
        if self
            .cache_manager
            .thumbnail_bucket_throttled(&file.path, bucket)
        {
            self.ui_ctx
                .request_repaint_after(crate::ui::cache::THUMBNAIL_REQUEST_COOLDOWN);
            return true;
        }
        let data = if let Some(ram) =
            self.ram_thumbnail(&file.path, bucket, ThumbnailPriority::Interactive)
        {
            ram
        } else {
            let epoch = self
                .thumbnail_request_epochs
                .get(&file.path)
                .copied()
                .unwrap_or(0);
            match ts_preview::poll_cached_thumbnail(
                &self.ui_ctx,
                file,
                &self.disk_cache,
                self.generation,
                epoch,
            ) {
                Poll::Pending => return true,
                Poll::Ready(None) => return status != TsStatus::Video,
                Poll::Ready(Some(data)) => data,
            }
        };
        self.queue_cached_thumbnail_upload(data, bucket);
        true
    }
}

#[cfg(test)]
#[path = "detail_thumbnail_tests.rs"]
mod tests;
