use super::super::row;
use super::*;
use crate::app::dual_panel::PanelSnapshot;
use crate::app::operations::folder_loading::allocate_folder_load_generation;
use crate::tabs::test_panel_snapshot;

const UPPER: &str = r"C:\Folder\A";
const LOWER: &str = r"C:\Folder\a";

fn listing(view: &str, destination_present: bool) -> PanelSnapshot {
    let mut panel = test_panel_snapshot(view);
    panel.generation = allocate_folder_load_generation();
    let folder = tab_listing_path(view);
    let mut items = vec![row(folder.join("file.txt")), row(folder.join("other.txt"))];
    if destination_present {
        items.push(row(folder.join("new.txt")));
    }
    panel.selected_file = Some(items[0].clone());
    panel
        .multi_selection
        .extend(items.iter().map(|i| i.path.clone()));
    panel.items = Arc::new(items);
    panel.all_items = panel.items.clone();
    panel
}

fn step(ctx: &egui::Context, panel: &mut PanelSnapshot, rename: &Rename<'_>) {
    let parent = matches_folder(
        &ImageViewerApp::normalized_listing_path(&panel.path),
        rename.old.parent().unwrap(),
    );
    assert!(parent);
    let search = OnceCell::new();
    let route = rename
        .for_panel(&panel.path, parent, &search)
        .expect("both physical routes must block the case-folded tag pass");
    match route.panel_change(&panel.path, parent, false) {
        Change::Revalidate => defer_reload(ctx, panel.generation, || {
            panel.generation = allocate_folder_load_generation();
            panel.generation
        }),
        Change::Rename => {
            let new = tab_listing_path(&panel.path).join(rename.name);
            route.update_selection(
                &mut panel.selected_file,
                &mut panel.multi_selection,
                Some(&new),
            );
            route.update_rows(
                &mut panel.all_items,
                &mut panel.items,
                &mut panel.items_revision,
                Some(&new),
            );
        }
        change => panic!("unexpected change: {change:?}"),
    }
}

#[test]
fn sibling_rows_and_command_targets_survive_both_directions_and_a_batch_focus_swap() {
    for (folder, reload) in [
        (UPPER, [false, true]),
        (LOWER, [true, false]),
        (r"C:\folder\A", [true, true]),
    ] {
        for present in [false, true] {
            let ctx = egui::Context::default();
            let mut left = listing(UPPER, present && reload[0]);
            let mut right = listing(LOWER, present && reload[1]);
            let first = Path::new(folder).join("file.txt");
            let rename = Rename::new(&first, "new.txt");
            for panel in [&mut left, &mut right] {
                step(&ctx, panel, &rename);
            }
            let generations = [left.generation, right.generation];
            let second = Path::new(folder).join("other.txt");
            let rename = Rename::new(&second, "last.txt");
            for panel in [&mut right, &mut left] {
                step(&ctx, panel, &rename);
            }
            assert_eq!([left.generation, right.generation], generations);
            for (panel, deferred) in [&left, &right].into_iter().zip(reload) {
                let mut expected = if deferred {
                    vec!["file.txt", "other.txt"]
                } else {
                    vec!["new.txt", "last.txt"]
                };
                if deferred && present {
                    expected.push("new.txt");
                }
                let paths: Vec<_> = expected
                    .iter()
                    .map(|n| Path::new(&panel.path).join(n))
                    .collect();
                assert_eq!(panel.items_revision, if deferred { 0 } else { 2 });
                assert!(Arc::ptr_eq(&panel.items, &panel.all_items));
                assert!(panel.items.iter().map(|item| &item.path).eq(&paths));
                assert_eq!(panel.selected_file.as_ref().unwrap().path, paths[0]);
                assert_eq!(
                    panel.multi_selection,
                    paths.into_iter().collect::<FxHashSet<_>>()
                );
            }
            assert_eq!(
                take_reloads(&ctx, right.generation, Some(left.generation)),
                (reload[1], reload[0])
            );
            // FinishedNoRefresh follows RenameBatchCompleted.
            assert_eq!(
                take_reloads(&ctx, right.generation, Some(left.generation)),
                (false, false)
            );
        }
    }
}

#[test]
fn directory_case_is_checked_before_exclusion_or_archive_rediscovery() {
    for name in ["Thumbs.db", "new.zip"] {
        let rename = Rename::new(Path::new(r"C:\Folder\A\file.txt"), name);
        assert_eq!(rename.panel_change(LOWER, true, false), Change::Revalidate);
    }
}

#[test]
fn equivalent_roots_prefixes_and_components_update_without_a_scan() {
    for (view, old) in [
        ("d:", r"D:\file.txt"),
        (r"\\?\d:\Folder\A", r"D:\Folder\A\file.txt"),
        ("d:/Folder/./A/", r"\\?\D:\Folder\A\file.txt"),
        (r"\??\D:\Folder\A", "d:/Folder/A/file.txt"),
        (r"\\.\D:\Folder\A", r"D:\Folder\A\file.txt"),
        ("//server/share/./A/", r"\\?\UNC\server\share\A\file.txt"),
    ] {
        let ctx = egui::Context::default();
        let mut panel = listing(view, false);
        step(&ctx, &mut panel, &Rename::new(Path::new(old), "new.txt"));
        let target = tab_listing_path(view).join("new.txt");
        assert_eq!(panel.items[0].path.as_os_str(), target.as_os_str());
        assert_eq!(panel.selected_file.unwrap().path, target);
        assert!(panel.multi_selection.contains(&target));
        assert_eq!(take_reloads(&ctx, panel.generation, None), (false, false));
    }
}
