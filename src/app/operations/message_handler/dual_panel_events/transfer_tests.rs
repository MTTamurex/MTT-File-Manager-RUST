use super::{
    inactive_operation_refresh, inactive_panel_reload_target, panel_matches_affected_folder,
    prepare_transfer_reloads, ImageViewerApp,
};
use crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

fn assert_transfer_reload(panel: &str, folders: &[&PathBuf], expected: Option<&str>) {
    let current_path_norm = ImageViewerApp::normalize_for_match(Path::new(panel));
    assert_eq!(
        panel_matches_affected_folder(&current_path_norm, folders),
        expected.is_some(),
        "active: {panel}"
    );
    let inactive = inactive_panel_reload_target(true, panel, folders);
    assert_eq!(
        inactive.as_deref().map(Path::as_os_str),
        expected.map(OsStr::new),
        "inactive: {panel}"
    );
}

#[test]
fn transfer_parents_match_both_panels_and_keep_the_view_spelling() {
    for (panel, file) in [
        (r"D:\Folder\", r"D:\Folder\file.txt"),
        (r"D:\Data\.\Folder", r"D:\Data\Folder\file.txt"),
        (
            r"\\?\UNC\server\share\Folder\",
            r"\\server\share\Folder\file.txt",
        ),
        (r"D:\Folder", r"\\?\D:\Folder\file.txt"),
    ] {
        let parent = Path::new(file).parent().unwrap().to_owned();
        assert_transfer_reload(panel, &[&parent], Some(panel));
    }
    assert_transfer_reload("D:", &[&PathBuf::from(r"D:\")], Some(r"D:\"));
    assert_transfer_reload(r"D:\", &[&PathBuf::from("d:")], Some(r"D:\"));
}

#[test]
fn transfer_batch_matches_sources_and_destination_once_and_skips_neighbors() {
    let folders = [
        PathBuf::from(r"D:\Source"),
        PathBuf::from(r"D:\Other"),
        PathBuf::from(r"\\?\d:\source\"),
        PathBuf::from(r"E:\Destination"),
    ];
    let affected: Vec<_> = folders.iter().collect();
    for panel in [r"D:\Source\", r"d:\Other", r"E:\Destination\"] {
        assert_transfer_reload(panel, &affected, Some(panel));
    }
    for panel in [
        r"D:\Source2",
        r"D:\Source\Child",
        r"E:\Destination2",
        r"E:\",
    ] {
        assert_transfer_reload(panel, &affected, None);
    }
}

#[test]
fn shared_transfer_folder_is_marked_once_per_listing_before_both_reads() {
    let parent = Path::new(r"D:\Folder");
    for (active, inactive, extra_marks) in [
        (r"D:\Folder", r"\\?\D:\Folder", 0),
        (r"D:\folder", r"D:\folder", 1),
        (r"D:\folder", r"D:\FOLDER", 2),
    ] {
        let dirty = DirectoryDirtyRegistry::new();
        let old = dirty.observe(Path::new(active));
        let version = dirty.mark_dirty(parent);
        let mut marks = 0;
        let reload = prepare_transfer_reloads(
            |view| panel_matches_affected_folder(view, &[parent]),
            Some(active),
            Some(inactive),
            &dirty,
            |path| {
                marks += 1;
                dirty.mark_dirty(path);
            },
        );
        assert_eq!(reload, (true, true));
        assert!(old.changed());
        assert_eq!(marks, extra_marks);
        assert_eq!(dirty.version(parent), Some(version));

        let first = dirty.observe(Path::new(active));
        let second = dirty.observe(Path::new(inactive));
        assert!(second.version().is_some());
        assert!(dirty.clear_dirty_if_version(Path::new(active), first.version()));
        assert!(!first.changed() && !second.changed());
    }
}

#[test]
fn parent_update_can_refresh_only_the_inactive_drive_root() {
    let dirty = DirectoryDirtyRegistry::new();
    let root = Path::new(r"D:\");
    let other = dirty.observe(Path::new(r"E:\Other"));
    let version = dirty.mark_dirty(root);
    let reload = prepare_transfer_reloads(
        |view| panel_matches_affected_folder(view, &[root]),
        None,
        Some("D:"),
        &dirty,
        |_| panic!("the reported root already has a version"),
    );
    assert_eq!(reload, (false, true));
    let scan = dirty.observe(root);
    assert_eq!(scan.version(), Some(version));
    assert!(dirty.clear_dirty_if_version(root, scan.version()));
    assert!(!scan.changed() && !other.changed() && dirty.is_empty());
}

#[test]
fn literal_output_parents_keep_drive_relative_files_out_of_both_root_spellings() {
    let root = Path::new(r"D:\");
    for view in ["D:", r"D:\"] {
        for file in ["D:file.png", "D:file.zip"] {
            let relative = Path::new(file).parent().unwrap();
            assert!(!ImageViewerApp::output_parent_matches_view(view, relative));
            assert!(panel_matches_affected_folder(view, &[relative]));
        }
        assert!(ImageViewerApp::output_parent_matches_view(view, root));
    }
}

#[test]
fn generic_refresh_routes_inactive_views_without_virtual_directory_keys() {
    use crate::domain::special_paths::{
        search_view_path, tag_view_path, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID,
    };
    use crate::tabs::test_panel_snapshot;

    let refresh = |view: &str| inactive_operation_refresh(&test_panel_snapshot(view));
    for view in [COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID] {
        assert_eq!(refresh(view), (false, None));
    }
    for view in [tag_view_path(1), search_view_path(2, r"D:\Folder")] {
        assert_eq!(refresh(&view), (true, None));
    }
    for view in [r"\\server", r"\\server\share\Folder"] {
        assert_eq!(refresh(view), (true, Some(PathBuf::from(view))));
    }
}
