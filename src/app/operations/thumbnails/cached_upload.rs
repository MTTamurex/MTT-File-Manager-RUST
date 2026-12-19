use super::{ImageViewerApp, PathBuf, ThumbnailData, ThumbnailPriority};

impl ImageViewerApp {
    pub(in crate::app::operations) fn thumbnail_bucket_throttled(
        &mut self,
        path: &PathBuf,
        bucket: u32,
    ) -> bool {
        // A smaller list thumbnail must never delay a detail quality upgrade.
        let upgrade = self
            .cache_manager
            .attempted_thumbnail_bucket_for(path)
            .is_some_and(|previous| bucket > previous);
        !upgrade && self.cache_manager.should_throttle_thumbnail_request(path)
    }

    pub(in crate::app::operations) fn ram_thumbnail(
        &mut self,
        path: &PathBuf,
        required_size: u32,
        priority: ThumbnailPriority,
    ) -> Option<ThumbnailData> {
        let (pixels, width, height) = self.cache_manager.get_rgba_data(path)?;
        // A lower-resolution tile must not prevent a detail quality upgrade.
        if (*width).max(*height) < required_size {
            return None;
        }
        let data = ThumbnailData {
            path: path.clone(),
            image_data: pixels.clone(),
            width: *width,
            height: *height,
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
        data: ThumbnailData,
        desired_bucket: u32,
    ) {
        // No worker channel completion will clear the caller's loading marker.
        self.cache_manager.finish_loading(&data.path);
        let pending_bytes = self.pending_thumbnail_rgba_bytes();
        let visible_paths = self.visible_grid_paths_snapshot();
        let pending_bytes =
            self.trim_pending_thumbnail_uploads_to_limit(pending_bytes, visible_paths.as_ref());
        if self.pending_thumbnails.len() >= self.current_pending_thumbnail_upload_limit()
            || pending_bytes.saturating_add(data.image_data.len())
                > self.current_pending_thumbnail_upload_byte_limit()
        {
            self.ui_ctx.request_repaint();
            return;
        }

        self.cache_manager
            .note_attempted_thumbnail_bucket(&data.path, desired_bucket);
        self.cache_manager.start_pending_upload(data.path.clone());
        self.cache_manager.note_thumbnail_request_sent(&data.path);
        self.pending_thumbnails.push_back(data);
    }
}
