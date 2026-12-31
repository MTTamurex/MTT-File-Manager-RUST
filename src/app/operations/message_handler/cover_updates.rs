use crate::app::init_workers::CoverScan;
use crate::app::state::ImageViewerApp;
use crate::domain::file_entry::FileEntry;
use crate::ui::cache::CacheManager;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod saved_tabs;

pub(super) enum CoverUpdate<'a> {
    Resolved(&'a HashMap<PathBuf, Option<PathBuf>>),
    Invalidated(&'a Path),
    Missing(&'a HashSet<PathBuf>),
}

impl CoverUpdate<'_> {
    /// Both panels can supply the hint used by a single shared preview.
    /// Apply removals to the same rows as discoveries, including the selection.
    pub(super) fn apply(
        &self,
        app: &mut ImageViewerApp,
        mut changed: impl FnMut(&FileEntry),
    ) -> bool {
        let mut modified = self.apply_to_panel(
            &mut app.all_items,
            Some(&mut app.items),
            &mut app.selected_file,
            &mut app.items_revision,
            &mut changed,
        );
        if let Some(panel) = app.dual_panel_inactive_state.as_mut() {
            modified |= self.apply_to_panel(
                &mut panel.all_items,
                (!panel.items_snapshot_compact).then_some(&mut panel.items),
                &mut panel.selected_file,
                &mut panel.items_revision,
                &mut changed,
            );
        }
        self.apply_to_saved_tabs(
            &mut app.tab_manager,
            app.dual_panel_enabled,
            app.dual_panel_active,
        );
        modified
    }

    fn apply_to_panel(
        &self,
        all: &mut Arc<Vec<FileEntry>>,
        rendered: Option<&mut Arc<Vec<FileEntry>>>,
        selected: &mut Option<FileEntry>,
        revision: &mut u64,
        changed: &mut impl FnMut(&FileEntry),
    ) -> bool {
        let shared = rendered
            .as_ref()
            .is_some_and(|items| Arc::ptr_eq(items, all));
        let mut modified = self.apply_to_listing(all, changed);
        if modified {
            *revision = revision.wrapping_add(1);
        }
        if let Some(items) = rendered {
            if shared {
                if modified {
                    *items = Arc::clone(all);
                }
            } else {
                modified |= self.apply_to_listing(items, changed);
            }
        }
        if let Some(item) = selected {
            modified |= self.apply_to_item(item, changed);
        }
        modified
    }

    fn changed_hint(&self, item: &FileEntry) -> Option<&Option<PathBuf>> {
        if !item.is_dir {
            return None;
        }
        let hint = match self {
            Self::Resolved(updates) => updates.get(&item.path)?,
            Self::Invalidated(folder) if item.path == *folder => &None,
            Self::Missing(files) if files.contains(item.folder_cover.as_ref()?) => &None,
            _ => return None,
        };
        (*hint != item.folder_cover).then_some(hint)
    }

    fn apply_to_item(&self, item: &mut FileEntry, changed: &mut impl FnMut(&FileEntry)) -> bool {
        let Some(hint) = self.changed_hint(item) else {
            return false;
        };
        changed(item);
        item.folder_cover.clone_from(hint);
        true
    }

    fn apply_to_listing(
        &self,
        items: &mut Arc<Vec<FileEntry>>,
        changed: &mut impl FnMut(&FileEntry),
    ) -> bool {
        // Replaying a hint must not clone a shared listing or invalidate an in-flight sort.
        let Some(first) = items
            .iter()
            .position(|item| self.changed_hint(item).is_some())
        else {
            return false;
        };
        for item in &mut Arc::make_mut(items)[first..] {
            self.apply_to_item(item, changed);
        }
        true
    }
}

pub(super) fn needs_invalidation(
    cache: &CacheManager,
    folder: &PathBuf,
    cover: Option<&Path>,
    hint_changed: bool,
) -> bool {
    // A texture can outlive its listing. Even a None -> None resolution
    // must retire it when the resolver confirms that no cover remains.
    let Some(cover) = cover else {
        return cache.has_folder_preview_state(folder);
    };
    // A new listing can already have the resolver's hint while the retained
    // pixels still belong to the previous cover.
    match cache.folder_preview_matches_cover(folder, cover) {
        Some(matches) => !matches,
        None => hint_changed && cache.has_folder_preview_state(folder),
    }
}

impl ImageViewerApp {
    pub(super) fn reconcile_restored_covers(&mut self, batch: &mut [FileEntry]) {
        reconcile_restored_covers(&mut self.cache_manager, batch, |folder| {
            if !self.show_folder_previews
                || self
                    .cover_worker_sender
                    .send(folder.clone(), CoverScan::Discover)
                    .is_err()
            {
                return false;
            }
            self.scanned_folders.put(folder.clone(), ());
            true
        });
    }
}

/// A restored hint bypasses the resolver. Check it before the grid can
/// reuse a full-size texture from a previous visit.
fn reconcile_restored_covers(
    cache: &mut CacheManager,
    batch: &mut [FileEntry],
    mut discover: impl FnMut(&PathBuf) -> bool,
) {
    for item in batch.iter_mut().filter(|item| item.is_dir) {
        if cache.take_cover_rediscovery(&item.path) && !item.is_archive() && discover(&item.path) {
            item.folder_cover = None;
            continue;
        }
        if let Some(cover) = item.folder_cover.as_deref() {
            if cache.folder_preview_matches_cover(&item.path, cover) == Some(false) {
                cache.invalidate_folder_preview(&item.path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inactive_cover_update_increments_revision_only_when_all_items_changes() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        let mut items = Arc::new(vec![FileEntry::from_path(folder.clone(), true)]);
        let mut revision = 4;
        let updates = HashMap::from([(folder.clone(), Some(folder.join("cover.jpg")))]);
        let update = CoverUpdate::Resolved(&updates);
        assert!(update.apply_to_panel(&mut items, None, &mut None, &mut revision, &mut |_| {}));
        assert_eq!(revision, 5);
        let original = items.clone();
        assert!(!update.apply_to_panel(&mut items, None, &mut None, &mut revision, &mut |_| {}));
        assert_eq!(revision, 5);
        assert!(Arc::ptr_eq(&original, &items));
    }

    #[test]
    fn folder_preview_missing_cover_is_removed_once_across_shared_listings() {
        let dir = tempfile::tempdir().unwrap();
        let mut folder = FileEntry::from_path(dir.path().join("folder"), true);
        let cover = folder.path.join("image.png");
        folder.folder_cover = Some(cover.clone());
        let mut first = Arc::new(vec![folder.clone()]);
        let mut second = first.clone();
        let mut affected = HashSet::new();
        let mut record = |item: &FileEntry| {
            affected.insert(item.path.clone());
        };
        assert!(!CoverUpdate::Missing(&HashSet::new()).apply_to_listing(&mut first, &mut record));
        assert!(Arc::ptr_eq(&first, &second));
        let missing = HashSet::from([cover]);
        let update = CoverUpdate::Missing(&missing);
        assert!(update.apply_to_listing(&mut first, &mut record));
        assert!(update.apply_to_listing(&mut second, &mut record));
        assert!(first[0].folder_cover.is_none() && second[0].folder_cover.is_none());
        assert_eq!(affected, HashSet::from([folder.path]));
    }

    #[test]
    fn folder_preview_discovery_updates_shared_rows_once_without_restarting_the_sort_on_replay() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        let mut all = Arc::new(vec![FileEntry::from_path(folder.clone(), true)]);
        let mut items = all.clone();
        let mut revision = 0;
        let cover = folder.join("cover.png");
        let updates = HashMap::from([(folder.clone(), Some(cover.clone()))]);
        let mut changed = HashSet::new();
        let mut selected = Some(items[0].clone());
        for expected in [true, false] {
            changed.clear();
            assert_eq!(
                CoverUpdate::Resolved(&updates).apply_to_panel(
                    &mut all,
                    Some(&mut items),
                    &mut selected,
                    &mut revision,
                    &mut |item| {
                        changed.insert(item.path.clone());
                    },
                ),
                expected
            );
            assert_eq!(revision, 1);
            assert_eq!(changed.contains(&folder), expected);
            assert_eq!(items[0].folder_cover.as_ref(), Some(&cover));
            assert_eq!(
                selected.as_ref().unwrap().folder_cover.as_ref(),
                Some(&cover)
            );
            assert!(Arc::ptr_eq(&items, &all));
        }
    }

    #[test]
    fn folder_preview_invalidation_clears_compact_and_filtered_panels_and_their_selection() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        let cover = folder.join("cover.png");
        let mut item = FileEntry::from_path(folder.clone(), true);
        item.folder_cover = Some(cover.clone());
        let mut other = FileEntry::from_path(dir.path().join("other"), true);
        other.folder_cover = Some(other.path.join("other.png"));
        let missing = HashSet::from([cover.clone()]);
        for update in [
            CoverUpdate::Invalidated(&folder),
            CoverUpdate::Missing(&missing),
        ] {
            let original = Arc::new(vec![other.clone(), item.clone()]);
            let mut changed = HashSet::new();
            for compact in [true, false] {
                let mut all = original.clone();
                let mut rendered = Arc::new(vec![item.clone()]);
                let mut selected = Some(item.clone());
                let mut revision = 0;
                for expected in [true, false] {
                    assert_eq!(
                        update.apply_to_panel(
                            &mut all,
                            (!compact).then_some(&mut rendered),
                            &mut selected,
                            &mut revision,
                            &mut |entry| {
                                changed.insert(entry.folder_cover.clone().unwrap());
                            },
                        ),
                        expected
                    );
                    assert_eq!(revision, 1);
                }
                assert_eq!(all[0].folder_cover, other.folder_cover);
                assert!(all[1].folder_cover.is_none());
                assert!(selected.unwrap().folder_cover.is_none());
                assert_eq!(rendered[0].folder_cover.is_some(), compact);
            }
            assert_eq!(changed, HashSet::from([cover.clone()]));
            assert_eq!(original[1].folder_cover.as_ref(), Some(&cover));
        }
    }

    #[test]
    fn folder_preview_retired_cover_is_rejected_even_if_the_listing_already_has_the_new_hint() {
        use crate::infrastructure::disk_cache::FolderPreviewSource;
        use crate::workers::folder_preview_worker::CachedFolderPreview;
        use eframe::egui;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_path_buf();
        let old = folder.join("old.png");
        let new = folder.join("new.png");
        std::fs::write(&old, b"image").unwrap();
        let mut cache = CacheManager::new();
        let image = Arc::new(egui::ColorImage::filled([16, 16], egui::Color32::WHITE));
        cache.put_folder_preview_for_cover(
            folder.clone(),
            egui::Context::default().load_texture(
                "preview",
                image.clone(),
                egui::TextureOptions::LINEAR,
            ),
            Some(old.clone()),
            None,
            false,
        );
        cache.put_folder_preview_rgba(
            folder.clone(),
            CachedFolderPreview {
                source: FolderPreviewSource::capture(&folder, Some(&old)).unwrap(),
                appearance: Default::default(),
                image,
            },
        );
        assert!(!needs_invalidation(&cache, &folder, Some(&old), false));
        assert!(!needs_invalidation(&cache, &folder, Some(&old), true));
        assert!(needs_invalidation(&cache, &folder, Some(&new), false));
        cache.remove_folder_preview_rgba(&folder);
        assert!(!needs_invalidation(&cache, &folder, Some(&old), false));
        assert!(needs_invalidation(&cache, &folder, Some(&new), false));
        let mut restored = FileEntry::from_path(folder.clone(), true);
        restored.folder_cover = Some(old);
        reconcile_restored_covers(
            &mut cache,
            std::slice::from_mut(&mut restored),
            |_| panic!(),
        );
        assert!(cache.has_folder_preview(&folder));
        restored.folder_cover = Some(new);
        reconcile_restored_covers(&mut cache, &mut [restored], |_| panic!());
        assert!(!cache.has_folder_preview(&folder));
    }

    #[test]
    fn folder_preview_manual_reload_rediscovers_only_requested_rows_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut cache = CacheManager::new();
        let mut rows = ["visible", "unknown", "other"].map(|name| {
            let mut item = FileEntry::from_path(dir.path().join(name), true);
            item.folder_cover = Some(item.path.join("previous.png"));
            item
        });
        rows[1].folder_cover = None;
        for item in &rows[..2] {
            cache.invalidate_folder_preview(&item.path);
            cache.rediscover_cover_on_reload(item.path.clone());
        }
        cache.cancel_folder_preview_jobs();
        cache.invalidate_folder_preview(&rows[0].path);
        let mut scans = Vec::new();
        reconcile_restored_covers(&mut cache, &mut rows, |path| {
            scans.push(path.clone());
            true
        });
        assert_eq!(scans, [rows[0].path.clone(), rows[1].path.clone()]);
        for item in &rows[..2] {
            assert!(item.folder_cover.is_none());
            assert!(cache.folder_preview_requires_validation(&item.path));
        }
        assert!(rows[2].folder_cover.is_some());
        rows[0].folder_cover = Some(rows[0].path.join("current.png"));
        reconcile_restored_covers(&mut cache, &mut rows, |_| panic!());
        assert!(rows[0].folder_cover.is_some());
    }

    #[test]
    fn folder_preview_discovery_checks_retained_textures_even_when_old_hint_is_missing() {
        let mut cache = CacheManager::new();
        let path = PathBuf::from("folder");
        let cover = path.join("image.png");
        assert!(!needs_invalidation(&cache, &path, Some(&cover), true));
        let texture = eframe::egui::Context::default().load_texture(
            "preview",
            eframe::egui::ColorImage::filled([16, 16], eframe::egui::Color32::WHITE),
            eframe::egui::TextureOptions::LINEAR,
        );
        cache.put_folder_preview(path.clone(), texture);
        assert!(needs_invalidation(&cache, &path, None, false));
        assert!(needs_invalidation(&cache, &path, Some(&cover), true));
        assert!(!needs_invalidation(&cache, &path, Some(&cover), false));
    }
}
