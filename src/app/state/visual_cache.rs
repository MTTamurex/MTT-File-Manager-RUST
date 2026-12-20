//! Keep shared visual caches consistent across navigation and soft reloads.
use super::{FileEntry, FxHashSet, ImageViewerApp, PathBuf};
use std::collections::HashMap;

#[derive(Clone)]
struct VisualSource {
    modified: u64,
    created: Option<u64>,
    size: u64,
    is_dir: bool,
    cover: Option<PathBuf>,
}

#[derive(Clone)]
pub struct StaleItemsSnapshot(HashMap<PathBuf, VisualSource>);

impl StaleItemsSnapshot {
    fn capture<'a>(items: impl Iterator<Item = &'a FileEntry>) -> Option<Self> {
        let sources: HashMap<_, _> = items
            .map(|item| {
                let source = VisualSource {
                    modified: item.modified,
                    created: item.created,
                    size: item.size,
                    is_dir: item.is_dir,
                    cover: item.folder_cover.clone(),
                };
                (item.path.clone(), source)
            })
            .collect();
        (!sources.is_empty()).then_some(Self(sources))
    }

    /// Leave just changed or removed paths. The cached subset is usually
    /// much smaller than the listing, so avoid indexing the entire new list.
    fn retain_stale(&mut self, listing: &[FileEntry]) {
        for item in listing {
            if self.0.is_empty() {
                break;
            }
            if self.0.get(&item.path).is_some_and(|old| {
                old.modified == item.modified
                    && old.created.zip(item.created).is_none_or(|(a, b)| a == b)
                    && old.size == item.size
                    && old.is_dir == item.is_dir
                    && old.cover == item.folder_cover
            }) {
                self.0.remove(&item.path);
            }
        }
    }
}

impl ImageViewerApp {
    pub(in crate::app) fn reset_folder_previews_for_navigation(&mut self) {
        // During the panel swap the active pane's paths are not accessible.
        if self.in_inactive_panel_context {
            return;
        }
        if self.should_preserve_inactive_dual_panel_thumbnail_pipeline() {
            if let Some(visible) = self.inactive_panel_visible_paths_snapshot() {
                self.retain_folder_preview_jobs(&visible);
            }
        } else {
            self.stop_folder_preview_work();
            self.scanned_folders.clear();
        }
    }

    pub(super) fn retain_folder_preview_jobs(&mut self, keep: &FxHashSet<PathBuf>) {
        self.cache_manager.cancel_folder_preview_jobs_except(keep);
        self.suppress_next_folder_preview_invalidation
            .retain(|path| keep.contains(path));
        let obsolete: Vec<_> = self
            .scanned_folders
            .iter()
            .filter(|(path, _)| !keep.contains(*path))
            .map(|(path, _)| path.clone())
            .collect();
        for path in obsolete {
            self.scanned_folders.pop(&path);
        }
    }

    pub(in crate::app) fn invalidate_listed_folder_preview(&mut self, path: &PathBuf) {
        // A full-size texture suppresses new loads, and a scanned marker
        // suppresses discovery when the listing lost its hint.
        self.cache_manager.invalidate_folder_preview(path);
        self.scanned_folders.pop(path);
        self.suppress_next_folder_preview_invalidation.remove(path);
    }

    pub(in crate::app) fn capture_stale_items_snapshot(&mut self) {
        if self.stale_items_snapshot.is_some() {
            return;
        }
        self.stale_items_snapshot =
            StaleItemsSnapshot::capture(self.all_items.iter().filter(|item| {
                let path = &item.path;
                self.cache_manager.has_thumbnail(path)
                    || self.cache_manager.has_rgba_data(path)
                    || self.cache_manager.is_failed(path)
                    || (item.is_dir
                        && (self.cache_manager.has_folder_preview_state(path)
                            || self.scanned_folders.contains(path)))
                    || self.item_icon_loader.has_cached_file_icon(path)
                    || self.loading_icons.contains_path(path)
                    || self.failed_icons.contains_path(path)
            }));
    }

    pub(in crate::app) fn reconcile_stale_visual_caches(&mut self) {
        let Some(mut snapshot) = self.stale_items_snapshot.take() else {
            return;
        };
        snapshot.retain_stale(&self.all_items);
        if snapshot.0.is_empty() {
            return;
        }
        self.pending_thumbnails
            .retain(|thumbnail| !snapshot.0.contains_key(&thumbnail.path));
        for (path, old) in &snapshot.0 {
            if old.is_dir {
                self.invalidate_listed_folder_preview(path);
            }
            self.cache_manager.texture_cache.pop(path);
            self.cache_manager.pop_rgba_data(path);
            self.cache_manager.failed_thumbnails.pop(path);
            self.cache_manager.forget_attempted_thumbnail_bucket(path);
            self.cache_manager.loading_set.remove(path);
            self.cache_manager.finish_pending_upload(path);
            crate::workers::thumbnail::clear_failure_cache(path);
            self.item_icon_loader.invalidate_file_icons(path);
            self.loading_icons.remove_path(path);
            self.failed_icons.remove_path(path);
        }
    }
}

#[test]
fn folder_preview_reload_detects_a_recreated_directory_with_the_same_modified_time() {
    let dir = tempfile::tempdir().unwrap();
    let mut item = FileEntry::from_path(dir.path().join("folder"), true);
    item.folder_cover = Some(item.path.join("cover.jpg"));
    item.created = Some(100);
    let mut snapshot = StaleItemsSnapshot::capture(std::iter::once(&item)).unwrap();
    item.created = Some(200);
    snapshot.retain_stale(std::slice::from_ref(&item));
    assert!(snapshot.0.contains_key(&item.path));
}

#[test]
fn folder_preview_reload_detects_changed_and_missing_hints_with_unchanged_timestamps() {
    let dir = tempfile::tempdir().unwrap();
    let mut items = ["same", "changed", "missing", "modified", "removed"].map(|name| {
        let mut item = FileEntry::from_path(dir.path().join(name), true);
        item.folder_cover = Some(item.path.join("cover.png"));
        item
    });
    let mut snapshot = StaleItemsSnapshot::capture(items.iter()).unwrap();
    items[1].folder_cover = Some(items[1].path.join("other.png"));
    items[2].folder_cover = None;
    items[3].modified += 1;
    snapshot.retain_stale(&items[..4]);
    assert!(!snapshot.0.contains_key(&items[0].path));
    for item in &items[1..] {
        assert!(snapshot.0.contains_key(&item.path));
    }
}
