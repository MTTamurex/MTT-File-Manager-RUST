use super::{aspect, FileEntry, ImageViewerApp, Listing};
use crate::domain::thumbnail::ThumbnailData;
use crate::ui::cache::CacheManager;
use eframe::egui;
use rustc_hash::FxHashMap;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

/// Index the bounded upload queue once per frame, without cloning pixels or paths.
pub(super) fn pending_ratios<'a>(
    queue: &'a VecDeque<ThumbnailData>,
    epochs: &HashMap<PathBuf, u64>,
) -> FxHashMap<&'a Path, f32> {
    queue
        .iter()
        .filter(|data| {
            data.width > 0
                && data.height > 0
                && !data.image_data.is_empty()
                && data.request_epoch == epochs.get(&data.path).copied().unwrap_or_default()
        })
        .map(|data| (data.path.as_path(), data.width as f32 / data.height as f32))
        .collect()
}

fn file_ratio(
    ctx: &egui::Context,
    cache: &CacheManager,
    item: &FileEntry,
    pending: &FxHashMap<&Path, f32>,
) -> Option<f32> {
    if !crate::ui::preview_panel::ts_preview::known_media(ctx, item) {
        // A TS signature can still identify this file as video.
        return (!crate::infrastructure::windows::mpeg_ts::has_ts_extension(&item.path))
            .then_some(1.0);
    }
    cache
        .texture_cache
        .peek(&item.path)
        .map(|texture| aspect(texture.size()))
        .or_else(|| pending.get(item.path.as_path()).copied())
        .or_else(|| {
            let (_, w, h) = cache.rgba_data_cache.peek(&item.path)?.data;
            (w > 0 && h > 0).then(|| w as f32 / h as f32)
        })
}

impl Listing {
    pub(super) fn cached_ratio(
        self,
        app: &ImageViewerApp,
        index: usize,
        pending: &FxHashMap<&Path, f32>,
    ) -> Option<f32> {
        let item = &app.items[index];
        if item.is_dir && !item.is_archive() {
            if app
                .item_icon_loader
                .has_registered_folder_icon(&item.path.to_string_lossy())
                || crate::infrastructure::onedrive::is_special_icon_folder(&item.path)
            {
                return Some(1.0);
            }
            if self.previews {
                if let Some(preview) = app.cache_manager.folder_preview_cache.peek(&item.path) {
                    let size = app.item_icon_loader.folder_preview_layout_size(preview);
                    return Some(aspect(size));
                }
                if item.folder_cover.is_some() {
                    // The composed preview uses this shape even if the icon
                    // pack supplies a square placeholder while it loads.
                    return app
                        .item_icon_loader
                        .native_folder_icon()
                        .map(|tex| aspect(tex.size()));
                }
            }
            return Some(self.folder_ratio);
        }
        if !self.thumbnails {
            return None;
        }
        file_ratio(&app.ui_ctx, &app.cache_manager, item, pending)
    }
}

#[test]
fn dimensions_are_available_during_upload_and_after_texture_eviction() {
    let ctx = egui::Context::default();
    let item = FileEntry::from_path("photo.jpg".into(), false);
    let mut cache = CacheManager::new();
    let queue = VecDeque::from([ThumbnailData {
        path: item.path.clone(),
        image_data: vec![255; 32].into(),
        width: 4,
        height: 2,
        requested_bucket: 128,
        generation: 1,
        request_epoch: 0,
        priority: crate::workers::thumbnail::ThumbnailPriority::Interactive,
        not_found: false,
        premultiplied: true,
    }]);
    let pending = pending_ratios(&queue, &HashMap::new());
    assert_eq!(file_ratio(&ctx, &cache, &item, &pending), Some(2.0));
    let stale = pending_ratios(&queue, &HashMap::from([(item.path.clone(), 1)]));
    assert_eq!(file_ratio(&ctx, &cache, &item, &stale), None);
    cache.put_rgba_data(item.path.clone(), vec![255; 32].into(), 2, 4);
    assert_eq!(file_ratio(&ctx, &cache, &item, &stale), Some(0.5));
    let image = egui::ColorImage::filled([4, 3], egui::Color32::WHITE);
    cache.put_thumbnail(
        item.path.clone(),
        ctx.load_texture("image", image, Default::default()),
    );
    assert_eq!(file_ratio(&ctx, &cache, &item, &pending), Some(4.0 / 3.0));
    cache.texture_cache.pop(&item.path);
    assert_eq!(file_ratio(&ctx, &cache, &item, &stale), Some(0.5));
}
