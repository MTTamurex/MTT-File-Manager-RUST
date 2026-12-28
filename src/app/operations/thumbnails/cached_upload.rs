use super::{pending, ImageViewerApp, PathBuf, ThumbnailData, ThumbnailPriority};

impl ImageViewerApp {
    pub(in crate::app::operations) fn ram_thumbnail(
        &mut self,
        path: &PathBuf,
        required_size: u32,
        priority: ThumbnailPriority,
    ) -> Option<ThumbnailData> {
        let cached = self.cache_manager.rgba_for_request(path, required_size)?;
        let (pixels, width, height) = &cached.data;
        let data = ThumbnailData {
            path: path.clone(),
            image_data: pixels.clone(),
            width: *width,
            height: *height,
            requested_bucket: cached.requested_bucket,
            generation: self.generation,
            request_epoch: self
                .thumbnail_request_epochs
                .get(path)
                .copied()
                .unwrap_or(0),
            priority,
            not_found: false,
            premultiplied: true,
        };
        self.cache_manager.thumbnail_trace.record_ram_cache_hit();
        Some(data)
    }

    pub(in crate::app::operations) fn queue_cached_thumbnail_upload(
        &mut self,
        mut data: ThumbnailData,
        desired_bucket: u32,
    ) {
        self.cache_manager.finish_loading(&data.path);
        // The other panel's snapshot is unavailable during a temporary swap.
        // Leave eviction to the upload pass and retry without setting a cooldown.
        let (max_items, max_bytes) = self.dual_panel_upload_limits.unwrap_or_else(|| {
            (
                self.current_pending_thumbnail_upload_limit(),
                self.current_pending_thumbnail_upload_byte_limit(),
            )
        });
        let queued = self.pending_thumbnails.len();
        let full = queued >= max_items;
        if full && !self.cache_manager.is_pending_upload(&data.path) {
            self.ui_ctx.request_repaint();
            return;
        }
        let bytes = self.pending_thumbnail_rgba_bytes();
        let existing = pending::find(
            &self.cache_manager,
            &mut self.pending_thumbnails,
            &data.path,
        );
        let replaced = existing.as_ref().map_or(0, |item| item.image_data.len());
        let remaining = max_bytes.saturating_sub(bytes.saturating_sub(replaced));
        if (full && existing.is_none()) || data.image_data.len() > remaining {
            self.ui_ctx.request_repaint();
            return;
        }

        // A small request can reuse the full-size image from RAM.
        data.requested_bucket = data.requested_bucket.max(desired_bucket).max(
            crate::workers::thumbnail::processing::get_bucket_size(data.width.max(data.height)),
        );
        self.cache_manager
            .commit_thumbnail_request(&data.path, data.requested_bucket);
        // RAM hits have no worker notification. The first one after a paused
        // drain may be visible, including when it upgrades an existing entry.
        if queued == 0 || self.thumbnail_uploads_waiting_for_scroll {
            self.thumbnail_uploads_waiting_for_scroll = false;
            self.ui_ctx.request_repaint();
        }
        if let Some(existing) = existing {
            pending::merge(
                existing,
                data,
                bytes,
                self.thumbnail_generation_gate.visible_generations(),
            );
            return;
        }
        self.cache_manager.start_pending_upload(data.path.clone());
        self.pending_thumbnails.push_back(data);
    }
}
