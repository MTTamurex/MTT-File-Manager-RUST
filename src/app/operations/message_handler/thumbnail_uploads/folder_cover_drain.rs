use crate::domain::file_entry::FileEntry;
use crate::ui::cache::FxHashSet;
use rustc_hash::FxHashMap;
use std::path::{Path, PathBuf};

pub(super) struct FolderCoverThumbnailUploadIndex<'a> {
    unlisted_covers: FxHashSet<&'a Path>,
}

impl<'a> FolderCoverThumbnailUploadIndex<'a> {
    pub(super) fn new(
        active_items: &[FileEntry],
        all_active_items: &'a [FileEntry],
        inactive_items: &'a [FileEntry],
    ) -> Self {
        // Only covers absent from both file listings can skip a texture.
        // A directory of ordinary files needs no path allocations at all.
        let mut unlisted_covers: FxHashSet<_> = all_active_items
            .iter()
            .chain(inactive_items)
            .filter(|item| item.is_dir)
            .filter_map(|item| item.folder_cover.as_deref())
            .collect();
        for item in active_items
            .iter()
            .chain(all_active_items)
            .chain(inactive_items)
        {
            if unlisted_covers.is_empty() {
                break;
            }
            unlisted_covers.remove(item.path.as_path());
        }
        Self { unlisted_covers }
    }

    pub(super) fn should_skip(&self, path: &PathBuf, selected_path: Option<&PathBuf>) -> bool {
        selected_path != Some(path) && self.unlisted_covers.contains(path.as_path())
    }
}

pub(super) struct FolderCoverFollowups {
    pub(super) folders_to_scan: Vec<PathBuf>,
    pub(super) previews_to_load: Vec<PathBuf>,
}

pub(super) fn folder_cover_followups(
    successful_thumb_paths: &[PathBuf],
    all_active_items: &[FileEntry],
    inactive_items: &[FileEntry],
) -> FolderCoverFollowups {
    let successful_set: FxHashSet<_> = successful_thumb_paths.iter().collect();
    // Track only the parents in this bounded batch. A known hint in either
    // panel takes precedence over an empty one while the other pane reloads.
    let mut parents: FxHashMap<_, _> = successful_thumb_paths
        .iter()
        .filter_map(|path| Some((path.parent()?, false)))
        .collect();
    let mut seen = FxHashSet::default();
    let mut previews_to_load = Vec::new();
    for item in all_active_items
        .iter()
        .chain(inactive_items)
        .filter(|item| item.is_dir)
    {
        if let Some(cover) = &item.folder_cover {
            parents.remove(item.path.as_path());
            if successful_set.contains(cover) && seen.insert(&item.path) {
                previews_to_load.push(item.path.clone());
            }
        } else if let Some(listed) = parents.get_mut(item.path.as_path()) {
            *listed = true;
        }
    }
    let mut folders_to_scan = Vec::new();

    for thumb_path in successful_thumb_paths {
        let Some(parent) = thumb_path.parent() else {
            continue;
        };
        if parents.remove(parent) == Some(true) {
            folders_to_scan.push(parent.to_path_buf());
        }
    }

    FolderCoverFollowups {
        folders_to_scan,
        previews_to_load,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::file_entry::SyncStatus;

    fn entry(path: &str, is_dir: bool, cover: Option<&str>) -> FileEntry {
        FileEntry {
            path: PathBuf::from(path),
            name: String::new(),
            is_dir,
            size: 0,
            modified: 0,
            created: None,
            folder_cover: cover.map(PathBuf::from),
            drive_info: None,
            sync_status: SyncStatus::None,
            is_hidden: false,
            recycle_bin: None,
        }
    }

    #[test]
    fn upload_index_preserves_active_all_and_inactive_semantics() {
        let active_items = [entry("active/visible.jpg", false, None)];
        let all_active_items = [
            entry("active/hidden.jpg", false, None),
            entry("active/folder", true, Some("active/folder/cover.jpg")),
        ];
        let inactive_items = [
            entry("inactive/visible.jpg", false, None),
            entry("inactive/folder", true, Some("inactive/folder/cover.jpg")),
        ];
        let index =
            FolderCoverThumbnailUploadIndex::new(&active_items, &all_active_items, &inactive_items);

        for item_path in [
            "active/visible.jpg",
            "active/hidden.jpg",
            "inactive/visible.jpg",
        ] {
            assert!(!index.should_skip(&PathBuf::from(item_path), None));
        }
        assert!(index.should_skip(&PathBuf::from("active/folder/cover.jpg"), None));
        assert!(index.should_skip(&PathBuf::from("inactive/folder/cover.jpg"), None));
        assert!(!index.should_skip(&PathBuf::from("unrelated.jpg"), None));

        let selected = PathBuf::from("active/folder/cover.jpg");
        assert!(!index.should_skip(&selected, Some(&selected)));
    }

    #[test]
    fn folder_preview_cover_in_one_pane_can_be_an_ordinary_file_in_the_other() {
        let cover = "folder/image.jpg";
        let folder = entry("folder", true, Some(cover));
        let file = entry(cover, false, None);
        let path = file.path.clone();
        let active = [folder];
        let inactive = [file];
        for (a, b) in [(&active, &inactive), (&inactive, &active)] {
            let index = FolderCoverThumbnailUploadIndex::new(a, a, b);
            assert!(!index.should_skip(&path, None));
        }
    }

    #[test]
    fn folder_preview_first_file_in_an_inactive_folder_triggers_one_scan_across_panels() {
        let active = [
            entry("root/shared", true, None),
            entry("root/reloading", true, None),
            entry("root/known", true, Some("root/known/cover.jpg")),
        ];
        let inactive = [
            entry("root/other", true, None),
            entry("root/shared", true, None),
            entry("root/reloading", true, Some("root/reloading/cover.jpg")),
            entry("root/known", true, Some("root/known/cover.jpg")),
        ];
        let successful = [
            "root/shared/cover.jpg",
            "root/other/first.jpg",
            "root/other/second.jpg",
            "root/reloading/cover.jpg",
            "root/known/cover.jpg",
        ]
        .map(PathBuf::from);
        let followups = folder_cover_followups(&successful, &active, &inactive);
        assert_eq!(
            followups.folders_to_scan,
            ["root/shared", "root/other"].map(PathBuf::from)
        );
        assert_eq!(
            followups.previews_to_load,
            ["root/known", "root/reloading"].map(PathBuf::from)
        );
    }

    #[test]
    fn followups_preserve_success_and_all_items_order() {
        let all_active_items = [
            entry("root/folder-b", true, Some("root/folder-b/cover.jpg")),
            entry("root/uncovered", true, None),
            entry("root/folder-a", true, Some("root/folder-a/cover.jpg")),
            entry("root/file.jpg", false, None),
        ];
        let successful = vec![
            PathBuf::from("root/uncovered/first.jpg"),
            PathBuf::from("root/folder-a/cover.jpg"),
            PathBuf::from("root/folder-b/cover.jpg"),
            PathBuf::from("root/uncovered/second.jpg"),
        ];
        let followups = folder_cover_followups(&successful, &all_active_items, &[]);

        assert_eq!(
            followups.folders_to_scan,
            vec![PathBuf::from("root/uncovered")]
        );
        assert_eq!(
            followups.previews_to_load,
            vec![
                PathBuf::from("root/folder-b"),
                PathBuf::from("root/folder-a")
            ]
        );
    }
}
