//! Decoded file pixels retain the quality of their own successful request.
//! A later dispatch can fail or be cancelled without changing these pixels.
use super::CacheManager;
use crate::domain::thumbnail::ThumbnailData;
use crate::workers::thumbnail::processing::get_bucket_size;
use std::path::PathBuf;
use std::sync::Arc;

pub struct CachedRgba {
    pub(crate) data: (Arc<Vec<u8>>, u32, u32),
    pub(crate) requested_bucket: u32,
}

impl CacheManager {
    pub fn has_rgba_data(&self, path: &PathBuf) -> bool {
        self.rgba_data_cache.contains(path)
    }

    pub fn get_rgba_data(&mut self, path: &PathBuf) -> Option<&(Arc<Vec<u8>>, u32, u32)> {
        self.rgba_data_cache.get(path).map(|entry| &entry.data)
    }

    pub(crate) fn rgba_for_request(&mut self, path: &PathBuf, size: u32) -> Option<&CachedRgba> {
        let entry = self.rgba_data_cache.get(path)?;
        let (_, width, height) = entry.data;
        (width.max(height) >= size || entry.requested_bucket >= get_bucket_size(size))
            .then_some(entry)
    }

    /// Raw pixels alone provide no evidence of a higher-resolution attempt.
    pub fn put_rgba_data(&mut self, path: PathBuf, data: Arc<Vec<u8>>, width: u32, height: u32) {
        self.put_rgba_for_bucket(path, data, width, height, 0);
    }

    pub(crate) fn put_rgba_for_bucket(
        &mut self,
        path: PathBuf,
        data: Arc<Vec<u8>>,
        width: u32,
        height: u32,
        requested_bucket: u32,
    ) {
        let bytes = data.len();
        let entry = CachedRgba {
            data: (data, width, height),
            requested_bucket,
        };
        // push reports both replacements and capacity evictions.
        if let Some((_, old)) = self.rgba_data_cache.push(path, entry) {
            self.rgba_data_bytes = self.rgba_data_bytes.saturating_sub(old.data.0.len());
        }
        self.rgba_data_bytes = self.rgba_data_bytes.saturating_add(bytes);
        self.enforce_rgba_budget(self.max_rgba_data_bytes);
        self.enforce_folder_preview_rgba_budget(
            self.max_rgba_data_bytes
                .saturating_sub(self.rgba_data_bytes),
        );
    }

    pub fn pop_rgba_data(&mut self, path: &PathBuf) -> Option<(Arc<Vec<u8>>, u32, u32)> {
        let entry = self.rgba_data_cache.pop(path)?;
        self.rgba_data_bytes = self.rgba_data_bytes.saturating_sub(entry.data.0.len());
        Some(entry.data)
    }

    pub(crate) fn remap_rgba_data(&mut self, old: &PathBuf, new: &PathBuf) {
        self.pop_rgba_data(new);
        if let Some(entry) = self.rgba_data_cache.pop(old) {
            // Moving the source keeps its exact byte count and completed bucket.
            self.rgba_data_cache.put(new.clone(), entry);
        }
    }

    pub(super) fn evict_lru_rgba(&mut self) -> bool {
        let Some((_, old)) = self.rgba_data_cache.pop_lru() else {
            self.rgba_data_bytes = 0;
            return false;
        };
        self.rgba_data_bytes = self.rgba_data_bytes.saturating_sub(old.data.0.len());
        true
    }

    pub(super) fn enforce_rgba_budget(&mut self, bytes: usize) -> usize {
        let before = self.rgba_data_cache.len();
        while self.rgba_data_bytes > bytes && self.evict_lru_rgba() {}
        before - self.rgba_data_cache.len()
    }

    /// An upgrade of a small source can return the exact size we already
    /// display. Remember that result without allocating a duplicate texture.
    pub(crate) fn thumbnail_already_cached(&mut self, data: &ThumbnailData) -> bool {
        let Some(texture) = self.texture_cache.peek(&data.path) else {
            return false;
        };
        let [w, h] = texture.size();
        let cached_side = w.max(h) as u32;
        if cached_side < data.width.max(data.height) {
            return false;
        }
        if let Some(entry) = self.rgba_data_cache.peek_mut(&data.path) {
            if (entry.data.1, entry.data.2) == (data.width, data.height) {
                entry.requested_bucket = entry.requested_bucket.max(data.requested_bucket);
            }
        }
        // If history expired, a smaller retry must not make a retained full
        // texture look like a low-resolution preview on the next render.
        let bucket = data.requested_bucket.max(get_bucket_size(cached_side));
        self.note_attempted_thumbnail_bucket(&data.path, bucket);
        self.thumbnail_trace.record_upload_already_cached();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    #[test]
    fn a_cancelled_upgrade_cannot_certify_lower_resolution_ram_pixels() {
        let mut cache = CacheManager::new();
        let path = PathBuf::from("image.jpg");
        let pixels = Arc::new(vec![255; 128 * 4]);
        cache.put_rgba_for_bucket(path.clone(), pixels.clone(), 128, 1, 128);
        cache.commit_thumbnail_request(&path, 512);
        cache.loading_set.dispatch(&path);
        cache.cancel_thumbnail_load(&path);
        assert!(cache.rgba_for_request(&path, 257).is_none());
        assert!(cache.rgba_for_request(&path, 128).is_some());

        // A full-size decode of a genuinely small source is reusable even
        // after the texture and the separate request history disappear.
        cache.put_rgba_for_bucket(path.clone(), pixels.clone(), 128, 1, 512);
        cache.forget_thumbnail_requests();
        let cached = cache.rgba_for_request(&path, 512).unwrap();
        assert!(Arc::ptr_eq(&cached.data.0, &pixels));
        assert_eq!(cache.estimate_ram_cache_usage(), pixels.len());
    }

    #[test]
    fn an_equal_size_upgrade_confirms_retained_pixels_without_another_upload() {
        let mut cache = CacheManager::new();
        let ctx = egui::Context::default();
        let path = PathBuf::from("image.jpg");
        let pixels = Arc::new(vec![255; 64 * 4]);
        let image = egui::ColorImage::from_rgba_premultiplied([64, 1], &pixels);
        cache.put_thumbnail(
            path.clone(),
            ctx.load_texture("test", image, Default::default()),
        );
        cache.put_rgba_for_bucket(path.clone(), pixels.clone(), 64, 1, 128);
        assert!(cache.rgba_for_request(&path, 512).is_none());
        assert!(cache.thumbnail_already_cached(&ThumbnailData {
            path: path.clone(),
            image_data: pixels,
            width: 64,
            height: 1,
            requested_bucket: 512,
            generation: 1,
            request_epoch: 0,
            priority: crate::workers::thumbnail::ThumbnailPriority::Interactive,
            not_found: false,
            premultiplied: true,
        }));
        assert_eq!(cache.attempted_thumbnail_bucket_for(&path), Some(512));
        assert!(cache.rgba_for_request(&path, 512).is_some());
        assert_eq!(cache.thumbnail_trace.uploads, 0);
    }

    #[test]
    fn a_late_small_retry_cannot_lower_the_quality_of_a_retained_texture() {
        let mut cache = CacheManager::new();
        let ctx = egui::Context::default();
        let path = PathBuf::from("image.jpg");
        let image = egui::ColorImage::filled([512, 1], egui::Color32::WHITE);
        cache.put_thumbnail(
            path.clone(),
            ctx.load_texture("test", image, Default::default()),
        );
        cache.forget_thumbnail_requests();
        assert!(cache.thumbnail_already_cached(&ThumbnailData {
            path: path.clone(),
            image_data: vec![255; 128 * 4].into(),
            width: 128,
            height: 1,
            requested_bucket: 128,
            generation: 1,
            request_epoch: 0,
            priority: crate::workers::thumbnail::ThumbnailPriority::Prefetch,
            not_found: false,
            premultiplied: true,
        }));
        assert!(!crate::ui::cache::thumbnail_needs_load(
            cache.texture_cache.peek(&path),
            &cache.attempted_thumbnail_bucket,
            &path,
            512,
        ));
    }

    #[test]
    fn uploaded_quality_tracks_the_result_and_preserves_a_live_upgrade() {
        let mut cache = CacheManager::new();
        let path = PathBuf::from("image.jpg");
        cache.commit_thumbnail_request(&path, 128);
        cache.finish_thumbnail_upload(&path, 512);
        assert_eq!(cache.attempted_thumbnail_bucket_for(&path), Some(512));
        cache.loading_set.dispatch(&path);
        cache.finish_thumbnail_upload(&path, 128);
        assert_eq!(cache.attempted_thumbnail_bucket_for(&path), Some(512));
        cache.finish_loading(&path);
        cache.finish_thumbnail_upload(&path, 128);
        assert_eq!(cache.attempted_thumbnail_bucket_for(&path), Some(128));
    }
}
