use super::{selected_entry_index, visible_selected_entry_index};
use crate::application::{grouping, sorting};
use crate::domain::file_entry::{
    FileEntry, FileVersion, FoldersPosition::Mixed, GroupMode, SortMode::Size, SyncStatus,
};
use crate::domain::file_tag::normalize_tag_path_key;
use crate::ui::cache::ThumbnailLoads;
use std::path::Path;

fn entry(name: &str, size: u64) -> FileEntry {
    FileEntry {
        path: format!(r"C:\Folder\{name}").into(),
        name: name.into(),
        is_dir: false,
        size,
        modified: 0,
        created: None,
        folder_cover: None,
        drive_info: None,
        sync_status: SyncStatus::None,
        is_hidden: false,
        recycle_bin: None,
    }
}

#[test]
fn metadata_and_visible_focus_follow_the_exact_path_after_reordering() {
    let all_items = [entry("A.txt", 10), entry("a.txt", 20)];
    let visible = [all_items[1].clone(), all_items[0].clone()];

    for (index, selected) in all_items.iter().enumerate() {
        let fresh = selected_entry_index(&all_items, &selected.path).unwrap();
        assert_eq!(fresh, index);
        let focused = visible_selected_entry_index(&visible, &all_items, selected.path()).unwrap();
        assert_eq!(focused, 1 - index);
        assert_eq!(visible[focused].size, selected.size);
    }
}

#[test]
fn filtered_size_sort_keeps_focus_and_thumbnail_on_the_exact_grouped_row() {
    let mut image = entry("Image.jpg", 30);
    image.modified = 42;
    image.created = Some(12);
    let mut folder = entry("images", 0);
    folder.is_dir = true;
    folder.folder_cover = Some(folder.path.join("cover.jpg"));
    let all = [
        image.clone(),
        entry("image.jpg", 10),
        folder.clone(),
        entry("other.jpg", 5),
        entry("image.png", 15),
    ];
    let mut loads = ThumbnailLoads::default();
    let load = loads.dispatch(image.path());

    let tags = all[..4]
        .iter()
        .map(|item| (normalize_tag_path_key(item.path()), vec![7]))
        .collect();
    let mut items = sorting::filter_items_opt_with_tags(&all, "image", Some(&[7]), &tags).unwrap();
    let sizes = [(folder.path.clone(), 20)].into();
    sorting::sort_items_with_folder_sizes(&mut items, Size, false, Mixed, &sizes);

    // The folder sorts between the images but appears in a separate size group.
    let groups = grouping::build_group_projection(&items, GroupMode::Size, false);
    let rows = grouping::visible_item_indices(&groups, None, items.len());
    assert_eq!(rows, [0, 2, 1]);
    let focused = visible_selected_entry_index(&items, &all, image.path()).unwrap();
    assert_eq!(focused, rows[1]);
    let row = &items[focused];
    assert_eq!(row.path, image.path);
    assert_eq!(FileVersion::from(row), FileVersion::from(&image));
    assert_eq!(loads.id(row.path()), Some(load));
    assert_eq!(loads.id(items[rows[0]].path()), None);

    let folder_row = &items[rows[2]];
    assert_eq!(folder_row.path, folder.path);
    assert_eq!(folder_row.folder_cover, folder.folder_cover);
    assert_eq!(folder_row.size, 0);
}

#[test]
fn missing_exact_path_still_matches_a_single_case_or_prefix_variant() {
    let items = [entry("other.txt", 10), entry("a.txt", 20)];
    for path in [
        r"C:\Folder\A.txt",
        r"\\?\C:\Folder\a.txt",
        r"\\?\C:\FOLDER\A.txt",
    ] {
        let path = Path::new(path);
        assert_eq!(selected_entry_index(&items, path), Some(1));
        assert_eq!(
            visible_selected_entry_index(&items[1..], &items, path),
            Some(0)
        );
    }
    assert_eq!(
        selected_entry_index(&items, Path::new(r"C:\Folder\missing.txt")),
        None
    );
}

#[test]
fn parent_alias_prefers_the_exact_leaf_and_rejects_a_third_spelling() {
    let mut items = [entry("A.txt", 10), entry("a.txt", 20)];
    for _ in 0..2 {
        for (path, size) in [(r"\\?\C:\Folder\a.txt", 20), (r"\\?\C:\Folder\A.txt", 10)] {
            let index = selected_entry_index(&items, Path::new(path)).unwrap();
            assert_eq!(items[index].size, size);
        }
        assert_eq!(
            selected_entry_index(&items, Path::new(r"\\?\C:\Folder\a.TXT")),
            None
        );
        items.reverse();
    }
}

#[test]
fn the_same_leaf_under_two_matching_parent_spellings_is_ambiguous() {
    let mut items = [entry("a.txt", 10), entry("a.txt", 20)];
    items[1].path = r"C:\FOLDER\a.txt".into();
    assert_eq!(
        selected_entry_index(&items, Path::new(r"\\?\C:\Folder\a.txt")),
        None
    );
    assert_eq!(selected_entry_index(&items, &items[1].path), Some(1));
}

#[test]
fn filtering_out_the_target_does_not_transfer_focus_to_its_sibling() {
    let all = [entry("A.txt", 10), entry("a.txt", 20)];
    for path in [r"C:\Folder\a.txt", r"\\?\C:\Folder\a.txt"] {
        let target = Path::new(path);
        assert_eq!(visible_selected_entry_index(&all[..1], &all, target), None);
        assert_eq!(
            visible_selected_entry_index(&all[1..], &all, target),
            Some(0)
        );
        assert_eq!(
            visible_selected_entry_index(&all[..1], &all[..1], target),
            Some(0)
        );
    }
}

#[test]
fn partial_list_does_not_transfer_focus_between_case_sensitive_parents() {
    let mut all = [entry("file.txt", 10), entry("file.txt", 20)];
    all[0].path = r"D:\Folder\A\file.txt".into();
    all[1].path = r"D:\Folder\a\file.txt".into();

    for _ in 0..2 {
        for (index, item) in all.iter().enumerate() {
            let focused = visible_selected_entry_index(&all, &all, item.path()).unwrap();
            assert_eq!(all[focused].size, item.size);

            let visible = std::slice::from_ref(item);
            let hidden = &all[1 - index];
            assert_eq!(
                visible_selected_entry_index(visible, &all, item.path()),
                Some(0)
            );
            assert_eq!(
                visible_selected_entry_index(visible, &all, hidden.path()),
                None
            );

            for alias in [r"\\?\D:\Folder\A\file.txt", r"\\?\D:\Folder\a\file.txt"] {
                assert_eq!(
                    visible_selected_entry_index(visible, &all, Path::new(alias)),
                    None
                );
            }
        }
        all.reverse();
    }
}
