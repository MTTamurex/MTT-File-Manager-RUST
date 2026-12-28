use super::{
    completion_matches_panel, panel_matches_affected_folder, tab_listing_path, ImageViewerApp,
};
use std::path::Path;

#[test]
fn rename_conversion_and_compression_match_the_parents_of_listed_files() {
    for view in [
        r"D:\Folder\",
        "D:/Folder/",
        r"D:\Data\.\Folder\",
        r"\\?\D:\Folder\",
        r"\\server\share\Folder\",
        r"\\?\UNC\server\share\Folder\",
        "D:",
        r"D:\",
        "D:folder",
    ] {
        let panel = ImageViewerApp::normalized_listing_path(view);
        let source = tab_listing_path(view).join("file.jpg");
        let parent = source.parent().unwrap();
        assert!(completion_matches_panel(&panel, parent), "rename: {view}");

        for name in ["file.png", "file.zip"] {
            let destination = parent.join(name);
            let folder = destination.parent().unwrap();
            let active = completion_matches_panel(&panel, folder);
            let inactive = panel_matches_affected_folder(view, &[folder]);
            assert_eq!((active, inactive), (true, true), "{view}: {name}");
        }
    }
}

#[test]
fn completion_matches_equivalent_components_but_keeps_distinct_parents_separate() {
    for (view, file, expected) in [
        (r"D:\Data\.\Folder\", r"d:\data\folder\file.png", true),
        (
            r"\\?\UNC\server\share\Folder\",
            r"\\server\share\Folder\file.zip",
            true,
        ),
        (r"D:\Folder\", r"D:\Folder2\file.png", false),
        (r"D:\Folder\", r"D:\Folder\child\file.zip", false),
        (r"D:\Folder\", r"E:\Folder\file.png", false),
        (
            r"\\server\share\Folder\",
            r"\\server\other\Folder\file.jpg",
            false,
        ),
        ("D:folder", r"D:\folder\file.png", false),
        (r"D:\folder\", r"D:folder\file.zip", false),
        ("D:", "D:file.jpg", false),
        (r"D:\", "D:file.png", false),
    ] {
        let panel = ImageViewerApp::normalized_listing_path(view);
        let parent = Path::new(file).parent().unwrap();
        assert_eq!(
            completion_matches_panel(&panel, parent),
            expected,
            "{view}: {file}"
        );
    }
}
