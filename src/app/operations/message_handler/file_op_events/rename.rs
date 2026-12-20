use super::ImageViewerApp;
use crate::domain::file_entry::FileEntry;
use crate::domain::thumbnail::ThumbnailData;
use crate::ui::cache::CacheManager;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

/// Only pixels from the source may survive a replacement. The destination
/// could have an older texture, a pending upload, or just a RAM entry.
pub(super) fn remap_thumbnail(
    cache: &mut CacheManager,
    pending: &mut VecDeque<ThumbnailData>,
    old: &PathBuf,
    new: &PathBuf,
) {
    cache.texture_cache.pop(new);
    cache.pop_rgba_data(new);
    cache.forget_attempted_thumbnail_bucket(new);
    if let Some(texture) = cache.texture_cache.pop(old) {
        cache.texture_cache.put(new.clone(), texture);
    }
    if let Some((data, w, h)) = cache.pop_rgba_data(old) {
        cache.put_rgba_data(new.clone(), data, w, h);
    }
    if let Some(bucket) = cache.attempted_thumbnail_bucket_for(old) {
        cache.note_attempted_thumbnail_bucket(new, bucket);
    }
    cache.forget_attempted_thumbnail_bucket(old);
    for path in [old, new] {
        cache.finish_pending_upload(path);
        cache.failed_thumbnails.pop(path);
        cache.forget_thumbnail_request_cooldown(path);
    }
    pending.retain_mut(|thumbnail| {
        if thumbnail.path == *new {
            return false;
        }
        if thumbnail.path == *old {
            thumbnail.path.clone_from(new);
            cache.start_pending_upload(new.clone());
        }
        true
    });
}

pub(super) fn apply_to_listing(
    items: &mut [FileEntry],
    old_path: &Path,
    old_path_norm: &str,
    new_path: &Path,
    new_name: &str,
) {
    if let Some(item) = items.iter_mut().find(|item| {
        item.path == old_path || ImageViewerApp::normalize_for_match(&item.path) == old_path_norm
    }) {
        apply_to_entry(item, new_path, new_name);
    }
}

pub(super) fn apply_to_entry(item: &mut FileEntry, new_path: &Path, new_name: &str) {
    // The listing survives a rename. Rebase the media hint along with the
    // directory before the preview worker can see the new path.
    if let Some(cover) = item.folder_cover.take() {
        item.folder_cover = cover
            .strip_prefix(&item.path)
            .ok()
            .map(|relative| new_path.join(relative));
    }
    item.path = new_path.to_path_buf();
    item.name = new_name.to_string();
}

#[test]
fn folder_preview_rename_rebases_the_cover_and_discards_unrelated_hints() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("before");
    let new = dir.path().join("after");
    let mut folder = FileEntry::from_path(old.clone(), true);
    folder.folder_cover = Some(old.join("image.jpg"));
    let mut items = [folder.clone()];
    apply_to_listing(&mut items, &old, "", &new, "after");
    assert_eq!(items[0].path, new);
    assert_eq!(items[0].name, "after");
    assert_eq!(items[0].folder_cover, Some(new.join("image.jpg")));

    folder.folder_cover = Some(dir.path().join("other").join("image.jpg"));
    apply_to_entry(&mut folder, &new, "after");
    assert!(folder.folder_cover.is_none());
}

#[test]
fn folder_preview_replacement_never_reuses_the_destination_file_pixels() {
    use crate::infrastructure::io_priority::IOPriority;
    use eframe::egui;
    let old = PathBuf::from("replacement.png");
    let new = PathBuf::from("cover.png");
    let ctx = egui::Context::default();
    for has_source in [false, true] {
        let mut cache = CacheManager::new();
        let mut pending = VecDeque::new();
        for (path, color) in [(&new, 10u8), (&old, 200)] {
            if !has_source && path == &old {
                continue;
            }
            let pixels = std::sync::Arc::new(vec![color; 16]);
            let image = egui::ColorImage::from_rgba_unmultiplied([2, 2], &pixels);
            cache.put_thumbnail(
                path.clone(),
                ctx.load_texture("file", image, egui::TextureOptions::LINEAR),
            );
            cache.put_rgba_data(path.clone(), pixels.clone(), 2, 2);
            cache.note_attempted_thumbnail_bucket(path, 512);
            cache.note_thumbnail_request_sent(path);
            cache.start_pending_upload(path.clone());
            pending.push_back(ThumbnailData {
                path: path.clone(),
                image_data: pixels,
                width: 2,
                height: 2,
                generation: 1,
                request_epoch: 0,
                priority: IOPriority::Interactive,
                not_found: false,
                premultiplied: false,
            });
        }
        let expected = cache.get_thumbnail(&old).map(|t| t.id());
        remap_thumbnail(&mut cache, &mut pending, &old, &new);
        assert_eq!(cache.get_thumbnail(&new).map(|t| t.id()), expected);
        assert_eq!(cache.is_pending_upload(&new), has_source);
        assert!(!cache.is_pending_upload(&old));
        assert!(!cache.should_throttle_thumbnail_request(&old));
        assert!(!cache.should_throttle_thumbnail_request(&new));
        assert_eq!(
            cache.attempted_thumbnail_bucket_for(&new),
            has_source.then_some(512)
        );
        assert_eq!(
            cache.get_rgba_data(&new).map(|p| p.0[0]),
            has_source.then_some(200)
        );
        assert_eq!(pending.len(), usize::from(has_source));
        if let Some(upload) = pending.front() {
            assert_eq!(upload.path, new);
            assert_eq!(upload.image_data[0], 200);
        }
    }
}
