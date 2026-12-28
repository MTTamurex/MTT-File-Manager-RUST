use super::*;
use crate::tabs::{test_panel_snapshot as snapshot, DualPanelTabs};
use PanelRecovery::*;

#[test]
fn a_visible_parent_reloads_in_either_panel_without_redirecting_its_history() {
    for (child, parent) in [
        (r"D:\Folder\Child", r"D:\Folder"),
        (r"\\?\D:\Folder\Child", "d:/Folder/./"),
        (r"D:\Folder\Child", r"\??\D:\Folder"),
        (
            r"\\?\UNC\server\share\Folder\Child",
            r"\\server\share\Folder",
        ),
        (r"D:\Child", "D:"),
    ] {
        for (active, other, expected) in [
            (parent, child, (ReloadParent, Redirect)),
            (child, parent, (Redirect, ReloadParent)),
        ] {
            let mut current = NavigationState::new(active.into(), false);
            let mut inactive = snapshot(other);
            let mut tabs = TabManager::new_at_path(active);
            let targets = prune_probe_histories(
                Path::new(child),
                &mut current,
                Some(&mut inactive),
                &mut tabs,
            );
            assert_eq!(targets, expected, "{active} / {other}");
            let (kept, removed) = if active == parent {
                (&current.navigation, &inactive.navigation)
            } else {
                (&inactive.navigation, &current.navigation)
            };
            assert_eq!(kept.current_path().map(String::as_str), Some(parent));
            assert!(removed.paths.is_empty());
        }
    }
}

#[test]
fn a_vanished_folder_redirects_only_its_own_tree() {
    for (root, view, expected) in [
        (r"\\?\C:\Folder\A", r"\??\C:\Folder\A", Redirect),
        (r"\\?\C:\Folder\A", "c:/Folder/./A/Child", Redirect),
        (r"\\?\C:\Folder\A", r"C:\Folder\A2\Child", Keep),
        (
            r"\\?\UNC\server\share\A",
            r"\\server\share\A\Child",
            Redirect,
        ),
        (r"\\?\UNC\server\share\A", r"\\server\share\a\Child", Keep),
        (r"D:\", "D:", Redirect),
        (r"D:\", "D:folder", Keep),
        (r"\", r"D:\Folder", Keep),
    ] {
        let mut current = NavigationState::new(root.into(), false);
        let mut inactive = snapshot(view);
        let mut tabs = TabManager::new_at_path(root);
        let targets = prune_probe_histories(
            Path::new(root),
            &mut current,
            Some(&mut inactive),
            &mut tabs,
        );
        assert_eq!(targets.0, Redirect);
        assert_eq!(targets.1, expected, "{view}");
        assert_eq!(inactive.navigation.paths.is_empty(), expected == Redirect);
    }
}

#[test]
fn an_inactive_disappearance_leaves_other_active_listings_alone() {
    for (child, active) in [
        (r"D:\Folder\A", r"D:\Folder\a"),
        (r"\\?\D:\Folder\A\Child", r"D:\Folder\a"),
        (r"D:\Folder\Child", r"D:\"),
        (r"D:\Child", "D:folder"),
        (r"D:\", r"E:\Other"),
        (r"D:\Folder\Child", r"E:\Other"),
    ] {
        let mut current = NavigationState::new(active.into(), false);
        let mut inactive = snapshot(child);
        let mut tabs = TabManager::new_at_path(active);
        let targets = prune_probe_histories(
            Path::new(child),
            &mut current,
            Some(&mut inactive),
            &mut tabs,
        );
        assert_eq!(targets, (Keep, Redirect), "{active} / {child}");
        assert_eq!(
            current.navigation.current_path(),
            Some(&current.current_path)
        );
    }
}

#[test]
fn the_active_timeline_and_recent_visits_keep_the_sibling_after_navigating_up() {
    let root = r"\\?\C:\Folder\A";
    for view in [r"C:\Folder\a", r"C:\Folder\a\Child", r"C:\folder\A\Child"] {
        let mut current = NavigationState::new(root.into(), false);
        current.navigation = NavigationHistory::new(view.into());
        current.navigation.navigate_to("c:/Folder/./A/Old".into());
        current.navigation.navigate_to(root.into());
        let mut inactive = snapshot(view);
        inactive.navigation = NavigationHistory::new(root.into());
        inactive.navigation.navigate_to(view.into());
        let mut tabs = TabManager::new_at_path(root);
        let targets = prune_probe_histories(
            Path::new(root),
            &mut current,
            Some(&mut inactive),
            &mut tabs,
        );
        assert_eq!(targets, (Redirect, Keep));
        current.navigation.navigate_to(r"C:\Folder".into());
        assert_eq!(current.navigation.recent_paths(5), [view]);
        assert_eq!(current.navigation.go_back().map(String::as_str), Some(view));
        assert_eq!(inactive.navigation.current_path(), Some(&inactive.path));
        assert!(inactive.navigation.recent_paths(5).is_empty());
        assert!(!inactive.navigation.can_go_back());
    }
}

#[test]
fn inactive_probe_prunes_saved_panel_and_closed_histories_without_moving_siblings() {
    let root = r"D:\Folder\A";
    let sibling = r"D:\Folder\a\Child";
    let mut current = NavigationState::new(sibling.into(), false);
    let mut inactive = snapshot(root);
    let mut tabs = TabManager::new_at_path(sibling);
    let hidden = tabs.new_background_tab_at(sibling).unwrap();
    let saved = &mut tabs.tabs[hidden];
    saved.pinned = true;
    saved.selected_item = Some(0);
    saved.dual_panel_inactive_state = Some(snapshot(r"\\?\D:\Folder\A\Old"));
    let mut panels = DualPanelTabs::new(snapshot(sibling), snapshot(root));
    let left = &mut panels.left.tabs[0];
    left.pinned = true;
    left.snapshot.selected_item = Some(0);
    left.snapshot.navigation = NavigationHistory::new(root.into());
    left.snapshot.navigation.navigate_to(sibling.into());
    saved.dual_panel_tabs = Some(panels);
    let closed = tabs.new_background_tab_at(sibling).unwrap();
    tabs.tabs[closed].navigation = NavigationHistory::new(root.into());
    tabs.tabs[closed].navigation.navigate_to(sibling.into());
    tabs.close_tab(closed);

    let targets = prune_probe_histories(
        Path::new(root),
        &mut current,
        Some(&mut inactive),
        &mut tabs,
    );
    assert_eq!(targets, (Keep, Redirect));
    let saved = &tabs.tabs[hidden];
    assert_eq!(saved.path, sibling);
    assert_eq!(saved.selected_item, Some(0));
    let panels = saved.dual_panel_tabs.as_ref().unwrap();
    let left = &panels.left.tabs[0].snapshot;
    assert_eq!(left.loaded_path, sibling);
    assert_eq!(left.selected_item, Some(0));
    assert!(!left.navigation.can_go_back());
    assert!(panels.right.tabs[0].snapshot.is_computer_view);
    let other = saved.dual_panel_inactive_state.as_ref().unwrap();
    assert!(other.is_computer_view);
    assert!(tabs.reopen_closed_tab());
    assert_eq!(tabs.active().path, sibling);
    assert!(!tabs.active().navigation.can_go_back());
}

#[test]
fn ordinary_delete_still_prunes_case_aliases() {
    let mut tabs = TabManager::new_at_path(r"D:\Folder\a\Child");
    tabs.remove_deleted_paths_from_histories(&[r"D:\Folder\A".into()]);
    assert!(tabs.active().is_computer_view);
}
