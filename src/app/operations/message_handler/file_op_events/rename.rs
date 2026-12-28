use super::super::dual_panel_events::probed_folder_key;
use super::ImageViewerApp;
use crate::domain::file_entry::FileEntry;
use crate::domain::file_tag::normalize_tag_path_key;
use crate::domain::thumbnail::ThumbnailData;
use crate::ui::cache::CacheManager;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod listing;
pub(super) use listing::{ends_batch, matches_folder};

pub(super) enum Origin {
    Worker,
    Organizer,
}

impl ImageViewerApp {
    pub(super) fn remap_visual_caches_for_paths(&mut self, moves: &[(PathBuf, PathBuf)]) {
        let changed = moves.iter().filter(|(old, new)| old != new);
        if changed.clone().next().is_none() {
            return;
        }
        // Each cancellation can scan the worker queue. Submit all names once.
        self.cancel_queued_thumbnails(changed.clone().flat_map(|(old, new)| [old, new]));
        for (old, new) in changed.clone() {
            for path in [old, new] {
                // A deferred retry may have released its loading marker already.
                self.bump_thumbnail_request_epoch(path);
                crate::workers::thumbnail::remove_from_unsafe_registry(path);
                crate::workers::thumbnail::clear_failure_cache(path);
                self.scanned_folders.pop(path);
                self.suppress_next_folder_preview_invalidation.remove(path);
            }
            if self.cache_manager.remap_folder_preview(old, new) {
                self.schedule_folder_cover_refresh(new);
            }
        }
        let epochs = &self.thumbnail_request_epochs;
        remap_thumbnails(
            &mut self.cache_manager,
            &mut self.pending_thumbnails,
            changed.map(|(old, new)| (old, new, epochs[new])),
        );
    }
}

fn remap_thumbnails<'a>(
    cache: &mut CacheManager,
    pending: &mut VecDeque<ThumbnailData>,
    moves: impl IntoIterator<Item = (&'a PathBuf, &'a PathBuf, u64)>,
) {
    // Index only pending uploads. Track their original names through chained
    // moves and replacements, then update the queue once in display order.
    let mut owners: HashMap<_, _> = pending.iter().map(|t| (&t.path, &t.path)).collect();
    let mut changes = HashMap::new();
    for (old, new, epoch) in moves {
        remap_cached_thumbnail(cache, old, new);
        if let Some(original) = owners.remove(new) {
            changes.insert(original.clone(), None);
        }
        if let Some(original) = owners.remove(old) {
            owners.insert(new, original);
            changes.insert(original.clone(), Some((new, epoch)));
        }
    }
    if !changes.is_empty() {
        pending.retain_mut(|thumbnail| match changes.get(&thumbnail.path) {
            None => true,
            Some(None) => false,
            Some(Some((target, epoch))) => {
                thumbnail.path.clone_from(target);
                thumbnail.request_epoch = *epoch;
                cache.start_pending_upload(thumbnail.path.clone());
                true
            }
        });
    }
}

/// Only pixels from the source may survive a replacement. The destination
/// could have an older texture, a pending upload, or just a RAM entry.
fn remap_cached_thumbnail(cache: &mut CacheManager, old: &PathBuf, new: &PathBuf) {
    // Cancel before moving the texture so a worker upgrade interrupted by
    // the rename can be retried at the destination. Ready pixels move below.
    cache.cancel_thumbnail_load(old);
    cache.finish_loading(new);
    cache.texture_cache.pop(new);
    cache.remap_rgba_data(old, new);
    cache.forget_attempted_thumbnail_bucket(new);
    if let Some(texture) = cache.texture_cache.pop(old) {
        cache.texture_cache.put(new.clone(), texture);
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
}

enum SourceKey {
    Folder(PathBuf),
    Search(PathBuf),
}

pub(super) struct Rename<'a> {
    old: &'a Path,
    key: SourceKey,
    name: &'a str,
}

impl<'a> Rename<'a> {
    pub(super) fn new(old: &'a Path, name: &'a str) -> Self {
        Self {
            old,
            key: SourceKey::Folder(normalize_tag_path_key(old).into()),
            name,
        }
    }

    pub(super) fn for_search(&self) -> Self {
        Self {
            key: SourceKey::Search(probed_folder_key(self.old)),
            ..*self
        }
    }

    pub(super) fn matches(&self, candidate: &Path) -> bool {
        match &self.key {
            SourceKey::Folder(key) => {
                // A physical listing can use its own spelling of the parent.
                candidate.file_name() == self.old.file_name()
                    && (candidate == self.old
                        || Path::new(&normalize_tag_path_key(candidate)) == key)
            }
            SourceKey::Search(key) => {
                // A filtered search can show only the other parent. Keep the
                // case of every component, even when the leaf is identical.
                if let Some(name) = candidate.file_name() {
                    // A verbatim path can still have '/' in its last component.
                    if Some(name) != key.file_name() && !name.as_encoded_bytes().contains(&b'/') {
                        return false;
                    }
                }
                candidate == self.old || candidate == key || probed_folder_key(candidate) == *key
            }
        }
    }

    fn apply_to_listing(
        &self,
        items: &mut Arc<Vec<FileEntry>>,
        target: Option<&Path>,
    ) -> Option<usize> {
        let index = items.iter().position(|item| self.matches(&item.path))?;
        let items = Arc::make_mut(items);
        if let Some(target) = target {
            apply_to_entry(&mut items[index], target, self.name);
        } else {
            items.remove(index);
        }
        Some(index)
    }
}

fn apply_to_entry(item: &mut FileEntry, new_path: &Path, new_name: &str) {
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

#[cfg(test)]
fn row(path: PathBuf) -> FileEntry {
    FileEntry {
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
        path,
        is_dir: false,
        size: 7,
        modified: 0,
        created: None,
        folder_cover: None,
        drive_info: None,
        sync_status: crate::domain::file_entry::SyncStatus::None,
        is_hidden: false,
        recycle_bin: None,
    }
}

#[test]
fn search_results_keep_the_full_spelling_across_unc_prefixes_and_separators() {
    let old = Path::new(r"\\server\share\Folder\A\file.txt");
    let search = Rename::new(old, "new.txt").for_search();
    let source = r"\\?\UNC\server\share\Folder\A/file.txt";
    let sibling = "//server/share/Folder/a/file.txt";
    for paths in [[source, sibling], [sibling, source]] {
        assert_eq!(
            paths.into_iter().find(|p| search.matches(Path::new(p))),
            Some(source)
        );
    }
    assert!(!search.matches(Path::new(sibling)));
    assert!(!search.matches(Path::new(r"\\server\share\Folder\A\FILE.txt")));
}

#[test]
fn folder_preview_rename_rebases_the_cover_and_discards_unrelated_hints() {
    let dir = Path::new("folder");
    let old = dir.join("before");
    let new = dir.join("after");
    let mut folder = row(old.clone());
    folder.is_dir = true;
    folder.size = 0;
    folder.folder_cover = Some(old.join("image.jpg"));
    let mut items = Arc::new(vec![folder.clone()]);
    Rename::new(&old, "after").apply_to_listing(&mut items, Some(&new));
    assert_eq!(items[0].path, new);
    assert_eq!(items[0].name, "after");
    assert_eq!(items[0].folder_cover, Some(new.join("image.jpg")));

    folder.folder_cover = Some(dir.join("other").join("image.jpg"));
    apply_to_entry(&mut folder, &new, "after");
    assert!(folder.folder_cover.is_none());
}

#[test]
fn rename_reopens_the_interrupted_upgrade_but_keeps_completed_small_images() {
    use eframe::egui;
    let ctx = egui::Context::default();
    let old = PathBuf::from("old.png");
    let new = PathBuf::from("new.png");
    for loading in [true, false] {
        let mut cache = CacheManager::new();
        let image = egui::ColorImage::filled([128, 64], egui::Color32::WHITE);
        cache.put_thumbnail(
            old.clone(),
            ctx.load_texture("test", image, Default::default()),
        );
        cache.commit_thumbnail_request(&old, 512);
        if loading {
            cache.start_loading(old.clone());
        }
        remap_thumbnails(&mut cache, &mut VecDeque::new(), [(&old, &new, 2)]);
        assert_eq!(
            cache.attempted_thumbnail_bucket_for(&new),
            Some(if loading { 128 } else { 512 })
        );
        assert!(!cache.is_loading(&old));
        assert!(!cache.thumbnail_bucket_throttled(&new, 512));
    }
}

#[cfg(test)]
fn upload(path: &Path, color: u8) -> ThumbnailData {
    ThumbnailData {
        path: path.to_owned(),
        image_data: std::sync::Arc::new(vec![color; 16]),
        width: 2,
        height: 2,
        requested_bucket: 512,
        generation: 1,
        request_epoch: 5,
        priority: crate::infrastructure::io_priority::IOPriority::Interactive,
        not_found: false,
        premultiplied: false,
    }
}

#[test]
fn batch_moves_remap_pending_pixels_in_order_and_retire_replaced_uploads() {
    let [a, b, c, d, e, other] =
        ["a.png", "b.png", "c.png", "d.png", "e.png", "other.png"].map(PathBuf::from);
    let mut cache = CacheManager::new();
    let mut pending = VecDeque::new();
    for (path, color) in [(&b, 1), (&a, 2), (&other, 3), (&c, 4), (&e, 5)] {
        cache.start_pending_upload(path.clone());
        pending.push_back(upload(path, color));
    }
    remap_thumbnails(
        &mut cache,
        &mut pending,
        [(&a, &b, 6), (&d, &e, 7), (&b, &c, 8)],
    );
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[0].path, c);
    assert_eq!(pending[0].image_data[0], 2);
    assert_eq!(pending[0].request_epoch, 8);
    assert_eq!(pending[1].path, other);
    assert_eq!(pending[1].image_data[0], 3);
    assert_eq!(pending[1].request_epoch, 5);
    assert!(cache.is_pending_upload(&c) && cache.is_pending_upload(&other));
    for path in [a, b, d, e] {
        assert!(!cache.is_pending_upload(&path));
    }
}

#[test]
fn folder_preview_replacement_never_reuses_the_destination_file_pixels() {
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
            let data = upload(path, color);
            let image = egui::ColorImage::from_rgba_unmultiplied([2, 2], &data.image_data);
            cache.put_thumbnail(
                path.clone(),
                ctx.load_texture("file", image, egui::TextureOptions::LINEAR),
            );
            cache.put_rgba_for_bucket(path.clone(), data.image_data.clone(), 2, 2, 512);
            cache.note_attempted_thumbnail_bucket(path, 512);
            cache.note_thumbnail_request_sent(path);
            cache.start_pending_upload(path.clone());
            pending.push_back(data);
        }
        let expected = cache.get_thumbnail(&old).map(|t| t.id());
        remap_thumbnails(&mut cache, &mut pending, [(&old, &new, 2)]);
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
            cache.rgba_for_request(&new, 512).map(|p| p.data.0[0]),
            has_source.then_some(200)
        );
        assert_eq!(
            cache.estimate_ram_cache_usage(),
            if has_source { 16 } else { 0 }
        );
        assert_eq!(pending.len(), usize::from(has_source));
        if let Some(upload) = pending.front() {
            assert_eq!(upload.path, new);
            assert_eq!(upload.request_epoch, 2);
            assert_eq!(upload.image_data[0], 200);
        }
    }
}
