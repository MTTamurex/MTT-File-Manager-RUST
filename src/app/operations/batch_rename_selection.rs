//! Share the batch-rename source policy between the command bar and F2.
use crate::app::batch_rename::BatchRenameSource;
use crate::app::ImageViewerApp;
use crate::domain::file_entry::FileEntry;
use crate::domain::network_location::{NetworkLocation, NetworkLocationKind};
use rustc_hash::FxHashSet;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

fn sources<'a>(
    items: Arc<Vec<FileEntry>>,
    selected: &'a FxHashSet<PathBuf>,
    mut allowed: impl FnMut(&Path) -> bool + 'a,
) -> impl Iterator<Item = BatchRenameSource> + 'a {
    // Own the snapshot so Miller-column sources remain valid while iterating.
    (0..items.len()).filter_map(move |index| {
        let item = &items[index];
        (item.drive_info.is_none() && selected.contains(&item.path) && allowed(&item.path)).then(
            || BatchRenameSource {
                path: item.path.clone(),
                // Listings mark archives as navigable. Only a zero-sized
                // archive entry needs a probe to distinguish it from a folder.
                is_dir: if item.is_dir && item.is_archive() {
                    (item.size > 0).then_some(false)
                } else {
                    Some(item.is_dir)
                },
            },
        )
    })
}

impl ImageViewerApp {
    pub(crate) fn can_batch_rename(&self) -> bool {
        self.multi_selection.len() > 1
            && !self.navigation_state.is_recycle_bin_view
            && self.batch_rename_sources().take(2).count() == 2
    }

    pub(crate) fn batch_rename_sources(&self) -> impl Iterator<Item = BatchRenameSource> + '_ {
        let current_path = Path::new(&self.navigation_state.current_path);
        let items = self
            .selected_file
            .as_ref()
            .and_then(|item| item.path.parent())
            .filter(|parent| *parent != current_path)
            .and_then(|parent| self.miller_columns.get_arc(parent))
            .unwrap_or_else(|| self.items.clone());
        sources(items, &self.multi_selection, |path| {
            !self.path_is_network_operation_root(path)
                && !crate::domain::file_entry::is_path_inside_existing_archive_file(path)
        })
        .map(|mut source| {
            if source.is_dir != Some(false)
                && is_link_file_location(&self.drive_state.network_locations, &source.path)
            {
                source.is_dir = Some(false);
            }
            source
        })
    }
}

/// Saved network locations are listed as folders, but one stored as a `.lnk`
/// file keeps that extension when renamed.
fn is_link_file_location(locations: &[NetworkLocation], path: &Path) -> bool {
    locations.iter().any(|location| {
        location.kind == NetworkLocationKind::LinkFile && location.matches_shortcut_path(path)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::batch_rename::{BatchRenameState, PreviewStatus, RenameMethod};
    use std::cell::Cell;

    fn items(names: &[&str]) -> Arc<Vec<FileEntry>> {
        Arc::new(
            names
                .iter()
                .map(|name| FileEntry::from_path(PathBuf::from(name), false))
                .collect(),
        )
    }

    #[test]
    fn multiple_eligible_files_enable_batch_rename_in_display_order() {
        let items = items(&["file2.txt", "file1.txt", "other.txt"]);
        let selected = [PathBuf::from("file1.txt"), PathBuf::from("file2.txt")]
            .into_iter()
            .collect();
        assert_eq!(
            sources(items.clone(), &selected, |_| true).take(2).count(),
            2
        );
        assert_eq!(
            sources(items, &selected, |_| true)
                .map(|source| source.path)
                .collect::<Vec<_>>(),
            vec![PathBuf::from("file2.txt"), PathBuf::from("file1.txt")]
        );
    }

    #[test]
    fn blocked_and_unselected_items_do_not_enable_batch_rename() {
        let items = items(&["file1.txt", "file2.txt", "other.txt"]);
        let selected = [PathBuf::from("file1.txt"), PathBuf::from("file2.txt")]
            .into_iter()
            .collect();
        assert_eq!(
            sources(items, &selected, |path| path != Path::new("file2.txt"))
                .take(2)
                .count(),
            1
        );
    }

    #[test]
    fn availability_check_stops_after_two_eligible_files() {
        let items = items(&["file1.txt", "file2.txt", "file3.txt"]);
        let selected = items.iter().map(|item| item.path.clone()).collect();
        let calls = Cell::new(0);
        assert_eq!(
            sources(items, &selected, |_| {
                calls.set(calls.get() + 1);
                true
            })
            .take(2)
            .count(),
            2
        );
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn drives_are_never_counted_as_batch_rename_sources() {
        let mut items = items(&["drive", "file.txt"]);
        Arc::make_mut(&mut items)[0].drive_info = Some(crate::domain::file_entry::DriveInfo {
            file_system: "NTFS".into(),
            total_space: 0,
            free_space: 0,
            drive_type: crate::infrastructure::windows::system_info::DriveType::Fixed,
            model: None,
            serial_number: None,
            firmware_revision: None,
            bus_type: None,
            health: None,
        });
        let selected = items.iter().map(|item| item.path.clone()).collect();
        assert_eq!(
            sources(items, &selected, |_| true)
                .map(|source| source.path)
                .collect::<Vec<_>>(),
            vec![PathBuf::from("file.txt")]
        );
    }

    #[test]
    fn folders_are_reported_as_folders() {
        let mut items = (*items(&["file.txt", "folder.name"])).clone();
        items[1].is_dir = true;
        let items = Arc::new(items);
        let selected = items.iter().map(|item| item.path.clone()).collect();
        let kinds: Vec<_> = sources(items, &selected, |_| true)
            .map(|source| source.is_dir)
            .collect();
        assert_eq!(kinds, [Some(false), Some(true)]);
    }

    #[test]
    fn navigable_archives_keep_their_extensions_across_methods() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ["first.7z", "second.zip", "file09.rar"].map(|name| dir.path().join(name));
        let mut entries = Vec::new();
        for path in &paths {
            std::fs::write(path, b"data").unwrap();
            entries.push(FileEntry::from_path(path.clone(), true));
        }
        let selected = paths.into_iter().collect();
        let mut state =
            BatchRenameState::from_selection(sources(Arc::new(entries), &selected, |_| true))
                .unwrap();
        let names = |state: &mut BatchRenameState| {
            state
                .compute_preview()
                .into_iter()
                .map(|row| row.new_name)
                .collect::<Vec<_>>()
        };
        assert_eq!(state.name_template, "first");
        assert_eq!(
            names(&mut state),
            ["first (1).7z", "first (2).zip", "first (3).rar"]
        );
        state.method = RenameMethod::Renumber;
        assert_eq!(names(&mut state), ["first.7z", "second.zip", "file01.rar"]);
        state.method = RenameMethod::Replace;
        state.replace.find = "zip".into();
        state.replace.replacement = "abc".into();
        assert_eq!(names(&mut state)[1], "second.zip");
        state.replace.include_extension = true;
        assert_eq!(names(&mut state)[1], "second.abc");
    }

    #[test]
    fn zero_sized_archives_and_folders_with_archive_suffixes_are_distinct() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder.zip");
        let file = dir.path().join("empty.ZIP");
        std::fs::create_dir(&folder).unwrap();
        std::fs::File::create(&file).unwrap();
        let entries = Arc::new(vec![
            FileEntry::from_path(folder.clone(), true),
            FileEntry::from_path(file.clone(), true),
        ]);
        let selected = [folder, file].into_iter().collect();
        let mut state =
            BatchRenameState::from_selection(sources(entries, &selected, |_| true)).unwrap();
        let rows = state.compute_preview();
        assert_eq!(state.name_template, "folder.zip");
        assert_eq!(rows[0].new_name, "folder.zip (1)");
        assert_eq!(rows[1].new_name, "folder.zip (2).ZIP");
        assert!(rows.iter().all(|row| row.status == PreviewStatus::Ready));

        state.method = RenameMethod::Replace;
        state.replace.find = "zip".into();
        state.replace.replacement = "abc".into();
        let rows = state.compute_preview();
        assert_eq!(rows[0].new_name, "folder.abc");
        assert_eq!(rows[0].status, PreviewStatus::Ready);
        assert_eq!(rows[1].new_name, "empty.ZIP");
        assert_eq!(rows[1].status, PreviewStatus::NoChanges);
    }

    #[test]
    fn only_a_link_file_location_keeps_its_extension() {
        let location = |path: &str, kind| NetworkLocation {
            shortcut_path: path.into(),
            path: r"\\server\share".into(),
            label: "share".into(),
            kind,
        };
        let locations = [
            location(r"C:\links\share.lnk", NetworkLocationKind::LinkFile),
            location(r"C:\links\folder", NetworkLocationKind::FolderShortcut),
        ];
        assert!(is_link_file_location(
            &locations,
            Path::new(r"C:\links\share.lnk")
        ));
        assert!(!is_link_file_location(
            &locations,
            Path::new(r"C:\links\folder")
        ));
        assert!(!is_link_file_location(
            &locations,
            Path::new(r"C:\links\other.lnk")
        ));
    }

    #[test]
    fn empty_or_single_selection_never_provides_a_batch() {
        let items = items(&["file1.txt", "file2.txt"]);
        for selected in [
            FxHashSet::default(),
            [PathBuf::from("file1.txt")].into_iter().collect(),
        ] {
            assert!(sources(items.clone(), &selected, |_| true).take(2).count() < 2);
        }
    }

    #[test]
    fn stale_selection_paths_are_not_added_to_the_batch() {
        let items = items(&["file1.txt"]);
        let selected = [PathBuf::from("file1.txt"), PathBuf::from("missing.txt")]
            .into_iter()
            .collect();
        assert_eq!(
            sources(items, &selected, |_| true)
                .map(|source| source.path)
                .collect::<Vec<_>>(),
            vec![PathBuf::from("file1.txt")]
        );
    }

    #[test]
    fn blocked_and_unselected_items_do_not_run_expensive_path_checks() {
        let mut items = items(&["drive", "other.txt", "file1.txt", "file2.txt"]);
        Arc::make_mut(&mut items)[0].drive_info = Some(crate::domain::file_entry::DriveInfo {
            file_system: "NTFS".into(),
            total_space: 0,
            free_space: 0,
            drive_type: crate::infrastructure::windows::system_info::DriveType::Fixed,
            model: None,
            serial_number: None,
            firmware_revision: None,
            bus_type: None,
            health: None,
        });
        let selected = [
            PathBuf::from("drive"),
            PathBuf::from("file1.txt"),
            PathBuf::from("file2.txt"),
        ]
        .into_iter()
        .collect();
        let checked = std::cell::RefCell::new(Vec::new());
        let count = sources(items, &selected, |path| {
            checked.borrow_mut().push(path.to_path_buf());
            true
        })
        .take(2)
        .count();
        assert_eq!(count, 2);
        assert_eq!(
            *checked.borrow(),
            vec![PathBuf::from("file1.txt"), PathBuf::from("file2.txt")]
        );
    }
}
