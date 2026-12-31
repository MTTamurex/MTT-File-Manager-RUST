use super::legacy_panels::LegacyPanelDefaults;
use super::*;
use crate::domain::file_entry::{FoldersPosition, GroupMode, SortMode, ViewMode};
use crate::domain::folder_lock::{FolderLock, FolderLockScope};
use crate::domain::special_paths::{search_view_path, tag_view_path, RECYCLE_BIN_VIEW_ID};
use crate::tabs::{test_panel_snapshot, TabManager, TabManagerSession};
use std::sync::{atomic::AtomicUsize, Arc};

fn defaults() -> LegacyPanelDefaults {
    LegacyPanelDefaults {
        view_mode: ViewMode::ColumnList,
        sort_mode: SortMode::Type,
        sort_mode_computer: SortMode::DriveLetter,
        sort_descending: false,
        folders_position: FoldersPosition::First,
        group_mode: GroupMode::None,
        group_descending: false,
    }
}

fn miller_lock() -> FolderLock {
    FolderLock {
        scope: FolderLockScope::Descendants,
        view_mode: ViewMode::Miller,
        grid_layout: None,
        sort_mode: SortMode::Size,
        sort_descending: true,
        folders_position: FoldersPosition::Last,
        group_mode: GroupMode::Date,
        group_descending: true,
    }
}

#[test]
fn legacy_right_focus_keeps_independent_history_and_load_token_on_the_left() {
    let mut manager = TabManager::new_at_path(r"C:\");
    assert_eq!(manager.active().legacy_panel_focus(), None);
    manager.active_mut().dual_panel_enabled = true;
    manager.active_mut().dual_panel_active = ActivePanel::Right;
    let restored = TabManagerSession::from_tab_manager(&manager).into_tab_manager();
    let active = restored.active();
    let focused = active.legacy_panel_focus().unwrap();
    assert_eq!(focused, ActivePanel::Right);

    let mut tabs = DualPanelTabs::new(
        test_panel_snapshot(&active.path),
        test_panel_snapshot(&active.path),
    );
    let other = &mut tabs
        .panel_mut(focused.other())
        .active_mut()
        .unwrap()
        .snapshot;
    other.navigation.navigate_to(r"C:\Documents".into());
    other.active_tag_filter = Some(4);
    other.sort_mode = SortMode::Size;
    let token = other.folder_load_generation.clone();
    let path = r"\\server\share\Documents";
    defaults().restore(other, path.into(), |_| false, &FolderLocks::default());
    assert_eq!(other.path, path);
    assert_eq!(other.path_input, path);
    assert_eq!(other.active_tag_filter, None);
    assert_eq!(other.view_mode, ViewMode::ColumnList);
    assert_eq!(other.sort_mode, SortMode::Size);
    assert!(!other.navigation.can_go_back());
    assert!(other.navigation.recent_paths(10).is_empty());
    other.navigation.navigate_to(format!(r"{path}\Folder"));
    assert_eq!(other.navigation.go_back().map(String::as_str), Some(path));
    assert!(Arc::ptr_eq(&token, &other.folder_load_generation));
    assert_eq!(tabs.right.active().unwrap().snapshot.path, r"C:\");
    assert_eq!(tabs.left.active().unwrap().snapshot.path, path);
    manager.active_mut().dual_panel_tabs = Some(tabs);
    assert_eq!(manager.active().legacy_panel_focus(), None);
}

#[test]
fn legacy_inactive_load_is_pending_only_until_requested() {
    let mut panel = test_panel_snapshot(r"C:\");
    let path = r"\\server";
    defaults().restore(&mut panel, path.into(), |_| false, &FolderLocks::default());
    assert!(panel.loaded_path.is_empty());
    assert_eq!(panel_listing(&panel), InitialListing::Request);

    // mark_folder_load_started records the path before handing off to a worker.
    panel.loaded_path.clone_from(&panel.path);
    for (loading, expected) in [
        (true, InitialListing::InFlight),
        (false, InitialListing::Current),
    ] {
        panel.is_loading_folder = loading;
        defaults().restore(&mut panel, path.into(), |_| false, &FolderLocks::default());
        assert_eq!(panel_listing(&panel), expected);
    }
}

#[test]
fn legacy_focus_switch_before_reveal_keeps_both_requests_including_explorer() {
    let pending = || {
        let mut panel = test_panel_snapshot(r"C:\");
        panel.loaded_path.clear();
        panel
    };
    for focused in [ActivePanel::Left, ActivePanel::Right] {
        for explorer in [false, true] {
            let mut tabs = DualPanelTabs::new(pending(), pending());
            let other = focused.other();
            defaults().restore(
                &mut tabs.panel_mut(other).active_mut().unwrap().snapshot,
                r"\\server\share".into(),
                |_| false,
                &FolderLocks::default(),
            );

            // Explorer can already have submitted its new active tab.
            if explorer {
                let mut target = test_panel_snapshot(r"D:\");
                target.is_loading_folder = true;
                tabs.add_tab(focused, target).unwrap();
            }
            let active = &mut tabs.panel_mut(focused).active_mut().unwrap().snapshot;
            if explorer {
                assert_eq!(panel_listing(active), InitialListing::InFlight);
            } else {
                assert_eq!(panel_listing(active), InitialListing::Request);
                active.loaded_path.clone_from(&active.path);
                active.is_loading_folder = true;
            }
            let token = active.folder_load_generation.clone();
            let inactive = &mut tabs.panel_mut(other).active_mut().unwrap().snapshot;
            assert_eq!(panel_listing(inactive), InitialListing::Request);
            inactive.loaded_path.clone_from(&inactive.path);
            inactive.is_loading_folder = true;
            assert!(!Arc::ptr_eq(&token, &inactive.folder_load_generation));

            // After the switch, reveal only checks the previously focused pane.
            let now_active = &tabs.panel(other).active().unwrap().snapshot;
            let now_inactive = &tabs.panel(focused).active().unwrap().snapshot;
            assert_eq!(now_active.loaded_path, r"\\server\share");
            assert_eq!(panel_listing(now_active), InitialListing::InFlight);
            assert_eq!(panel_listing(now_inactive), InitialListing::InFlight);
            assert!(Arc::ptr_eq(&token, &now_inactive.folder_load_generation));
        }
    }
}

#[test]
fn legacy_computer_fallback_drops_the_source_lock_before_view_setup() {
    for path in [COMPUTER_VIEW_ID, "shell:invalid", "", &tag_view_path(7)] {
        let mut panel = test_panel_snapshot(r"C:\");
        panel.current_folder_locked = true;
        panel.active_tag_filter = Some(7);
        panel.group_mode = GroupMode::Date;
        panel.sort_descending = true;
        defaults().restore(&mut panel, path.into(), |_| false, &FolderLocks::default());
        assert_eq!(panel.path, COMPUTER_VIEW_ID);
        assert_eq!(panel.path_input, COMPUTER_VIEW_ID);
        assert_eq!(panel.navigation.current_path(), Some(&panel.path));
        assert!(panel.is_computer_view);
        assert!(!panel.is_recycle_bin_view);
        assert_eq!(panel.active_tag_filter, None);
        assert!(!panel.current_folder_locked);
        assert_eq!(panel.view_mode, ViewMode::ColumnList);
        assert_eq!(panel.sort_mode, SortMode::DriveLetter);
        assert!(!panel.sort_descending);
        assert_eq!(panel.group_mode, GroupMode::None);
        assert_eq!(panel_listing(&panel), InitialListing::Virtual);
    }
}

#[test]
fn legacy_panel_restores_editable_settings_without_copying_them_to_the_next_folder() {
    let path = r"\\server\share\Folder";
    let mut view = miller_lock();
    view.scope = FolderLockScope::Editable;
    let locks = FolderLocks::from([(path.into(), view)]);
    let mut panel = test_panel_snapshot(COMPUTER_VIEW_ID);
    panel.is_computer_view = true;
    defaults().restore(&mut panel, path.into(), |_| false, &locks);
    assert!(!panel.current_folder_locked);
    assert_eq!(panel.view_mode, ViewMode::Miller);
    assert_eq!(panel.sort_mode, SortMode::Size);
    assert_eq!(panel.group_mode, GroupMode::Date);

    defaults().restore(
        &mut panel,
        r"\\server\share\Other".into(),
        |_| false,
        &locks,
    );
    assert!(!panel.current_folder_locked);
    assert_eq!(panel.view_mode, defaults().view_mode);
    assert_eq!(panel.sort_mode, defaults().sort_mode);
    assert_eq!(panel.group_mode, defaults().group_mode);
}

#[test]
fn legacy_destination_replaces_locked_or_computer_sort_with_its_own_settings() {
    let root = r"\\server\share\Documents";
    let locks = FolderLocks::from([(root.into(), miller_lock())]);
    let mut panel = test_panel_snapshot(COMPUTER_VIEW_ID);
    panel.is_computer_view = true;
    panel.sort_mode = SortMode::DriveLetter;
    defaults().restore(&mut panel, r"\\server".into(), |_| false, &locks);
    assert_eq!(panel.sort_mode, SortMode::Type);
    assert!(!panel.is_computer_view);

    defaults().restore(&mut panel, format!(r"{root}\Folder"), |_| false, &locks);
    assert!(panel.current_folder_locked);
    assert_eq!(panel.view_mode, ViewMode::Miller);
    assert_eq!(panel.group_mode, GroupMode::Date);
    defaults().restore(&mut panel, tag_view_path(1), |id| id == 1, &locks);
    assert_eq!(panel.active_tag_filter, Some(1));
    assert_eq!(panel.navigation.current_path(), Some(&panel.path));
    assert!(!panel.current_folder_locked);
    assert_eq!(panel.view_mode, ViewMode::ColumnList);
    assert_eq!(panel.sort_mode, SortMode::Type);
    assert_eq!(panel.folders_position, FoldersPosition::First);
    assert_eq!(panel.group_mode, GroupMode::None);
    assert!(!panel.sort_descending && !panel.group_descending);
    assert_eq!(panel_listing(&panel), InitialListing::Virtual);
}

#[test]
fn inactive_miller_lock_is_ready_before_restoring_a_focused_pin() {
    let root = r"D:\Documents";
    let locks = FolderLocks::from([(root.to_owned(), miller_lock())]);
    for active in [ActivePanel::Left, ActivePanel::Right] {
        for shell in [false, true] {
            let mut tabs = DualPanelTabs::new(test_panel_snapshot(root), test_panel_snapshot(root));
            tabs.panel_mut(active).active_mut().unwrap().pinned = true;
            let mut other = test_panel_snapshot(r"D:\Documents\Folder");
            other.loaded_path.clear();
            let token = other.folder_load_generation.clone();
            tabs.add_tab(active.other(), other).unwrap();

            let result = prepare_startup_panels(Some(&mut tabs), active, shell, &locks);
            let set = tabs.panel(active.other());
            assert_eq!(set.tabs[0].snapshot.view_mode, ViewMode::List);
            let selected = &set.active().unwrap().snapshot;
            assert!(selected.current_folder_locked);
            assert_eq!(selected.view_mode, ViewMode::Miller);
            assert_eq!(selected.sort_mode, SortMode::Size);
            assert!(Arc::ptr_eq(&token, &selected.folder_load_generation));
            assert_eq!(result.is_some(), shell);
            if let Some((_, other, listing)) = result {
                assert_eq!(other.view_mode, ViewMode::Miller);
                assert_eq!(listing, InitialListing::Request);
            }
        }
    }
}

#[test]
fn explorer_reuses_the_selected_inactive_panel_of_another_main_tab_at_startup() {
    let destination = r"D:\Documents";
    let tag = tag_view_path(7);
    let tag_lock = FolderLock {
        scope: FolderLockScope::CurrentFolder,
        view_mode: ViewMode::Grid,
        ..miller_lock()
    };
    let locks = FolderLocks::from([
        (destination.to_owned(), miller_lock()),
        (tag.clone(), tag_lock),
    ]);
    for (focus, path, view) in [
        (ActivePanel::Right, r"D:\Documents\Folder", ViewMode::Miller),
        (ActivePanel::Left, tag.as_str(), ViewMode::Grid),
    ] {
        let mut manager = TabManager::new_at_path(r"C:\");
        let index = manager.new_background_tab_at(destination).unwrap();
        let mut tabs = DualPanelTabs::new(
            test_panel_snapshot(destination),
            test_panel_snapshot(destination),
        );
        let focused = &mut tabs.panel_mut(focus).active_mut().unwrap().snapshot;
        focused.loaded_path.clear();
        focused.active_tag_filter = Some(3);
        let mut other = test_panel_snapshot(path);
        other.loaded_path.clear();
        other.active_tag_filter = Some(7);
        other.view_mode = ViewMode::ColumnList;
        other.sort_mode = SortMode::Type;
        other.generation = 2;
        other.folder_load_generation = Arc::new(AtomicUsize::new(other.generation));
        let token = other.folder_load_generation.clone();
        tabs.add_tab(focus.other(), other).unwrap();
        let target = &mut manager.tabs[index];
        target.dual_panel_enabled = true;
        target.dual_panel_active = focus;
        target.dual_panel_tabs = Some(tabs);
        target.active_tag_filter = Some(3);

        assert!(!manager.active().dual_panel_enabled);
        let matched = manager.matching_tab(None, destination).unwrap();
        assert_eq!(matched, index);
        manager.switch_to(matched);
        let tab = manager.active_mut();
        let restored = tab.restore_inactive_panel(Some(&locks)).unwrap();
        assert!(restored.current_folder_locked);
        assert_eq!(restored.view_mode, view);
        assert_eq!(restored.sort_mode, SortMode::Size);
        assert_eq!(restored.folders_position, FoldersPosition::Last);
        assert_eq!(restored.group_mode, GroupMode::Date);
        assert!(restored.sort_descending && restored.group_descending);
        assert_eq!(restored.path, path);
        assert_eq!(restored.active_tag_filter, Some(7));
        assert!(restored.loaded_path.is_empty() && !restored.is_loading_folder);
        assert_eq!(restored.generation, 2);
        assert!(Arc::ptr_eq(&token, &restored.folder_load_generation));

        assert_eq!(tab.path, destination);
        assert_eq!(tab.active_tag_filter, Some(3));
        assert_eq!(tab.dual_panel_active, focus);
        let tabs = tab.dual_panel_tabs.as_ref().unwrap();
        let focused = &tabs.panel(focus).active().unwrap().snapshot;
        assert_eq!(focused.active_tag_filter, Some(3));
        assert_eq!(panel_listing(focused), InitialListing::Request);
        assert!(!Arc::ptr_eq(&token, &focused.folder_load_generation));
        let set = tabs.panel(focus.other());
        assert_eq!(set.active_tab, 1);
        assert_eq!(set.tabs[0].snapshot.view_mode, ViewMode::List);

        // An unlocked startup and a later tab switch both keep the saved settings.
        let unlocked = FolderLocks::default();
        for startup_locks in [Some(&unlocked), None] {
            let saved = tab.restore_inactive_panel(startup_locks).unwrap();
            assert!(!saved.current_folder_locked);
            assert_eq!(saved.view_mode, ViewMode::ColumnList);
            assert_eq!(saved.sort_mode, SortMode::Type);
            assert_eq!(saved.group_mode, GroupMode::None);
        }
        tab.dual_panel_enabled = false;
        assert!(tab.restore_inactive_panel(Some(&locks)).is_none());
    }
}

#[test]
fn startup_applies_only_the_matching_tag_lock_and_keeps_unlocked_tab_settings() {
    let exact = FolderLock {
        scope: FolderLockScope::CurrentFolder,
        view_mode: ViewMode::Grid,
        sort_mode: SortMode::Date,
        folders_position: FoldersPosition::Mixed,
        group_mode: GroupMode::Type,
        ..miller_lock()
    };
    let locks = FolderLocks::from([(tag_view_path(1), exact)]);
    let mut tag = test_panel_snapshot(&tag_view_path(1));
    tag.active_tag_filter = Some(1);
    tag.apply_startup_folder_lock(&locks);
    assert!(tag.current_folder_locked);
    assert_eq!(tag.view_mode, ViewMode::Grid);
    assert_eq!(tag.sort_mode, SortMode::Date);
    assert!(tag.sort_descending);
    assert_eq!(tag.folders_position, FoldersPosition::Mixed);
    assert_eq!(tag.group_mode, GroupMode::Type);
    assert!(tag.group_descending);
    assert_eq!(tag.active_tag_filter, Some(1));

    for path in [tag_view_path(2), r"D:\".to_owned()] {
        let mut other = test_panel_snapshot(&path);
        other.current_folder_locked = true;
        other.sort_mode = SortMode::Size;
        other.apply_startup_folder_lock(&locks);
        assert!(!other.current_folder_locked);
        assert_eq!(other.view_mode, ViewMode::List);
        assert_eq!(other.sort_mode, SortMode::Size);
    }
}

#[test]
fn startup_leaves_computer_recycle_bin_and_search_to_their_view_setup() {
    for path in [
        COMPUTER_VIEW_ID,
        RECYCLE_BIN_VIEW_ID,
        &search_view_path(3, r"D:\"),
    ] {
        let locks = FolderLocks::from([(path.to_owned(), miller_lock())]);
        let mut other = test_panel_snapshot(path);
        other.apply_startup_folder_lock(&locks);
        assert!(!other.current_folder_locked);
        assert_eq!(other.view_mode, ViewMode::List);
    }
}
