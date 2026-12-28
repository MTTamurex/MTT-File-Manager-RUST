use crate::app::dual_panel::PanelSnapshot;
use crate::app::operations::folder_loading::tab_listing_path;
use crate::app::state::ImageViewerApp;
use crate::domain::file_tag::normalize_tag_path_key;
use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

mod hidden;
mod listing_changes;
mod subtrees;

#[cfg(test)]
mod drive_root_tests;

fn panel_path_matches_folder(panel_path: &str, normalized_folder: &str) -> bool {
    tab_listing_key(panel_path) == Path::new(normalized_folder)
}

fn tab_listing_key(view: &str) -> PathBuf {
    match tab_listing_path(view) {
        Cow::Borrowed(path) => normalize_panel_path(path),
        // The only owned spelling is an expanded drive root.
        Cow::Owned(mut root) => {
            root.as_mut_os_str().make_ascii_lowercase();
            root
        }
    }
}

fn normalize_panel_path(path: &Path) -> PathBuf {
    PathBuf::from(normalize_tag_path_key(path))
}

pub(super) fn is_filesystem_panel_path(path: &str) -> bool {
    super::probe_paths::is_filesystem_probe_target(path)
}

pub(super) fn has_panel_tab_snapshot_for_path(app: &ImageViewerApp, path: &Path) -> bool {
    let normalized_path = normalize_tag_path_key(path);
    let matches = |view: &str| panel_path_matches_folder(view, &normalized_path);
    app.tab_manager.tabs.iter().any(|outer_tab| {
        matches(&outer_tab.path)
            || outer_tab
                .dual_panel_inactive_state
                .as_ref()
                .is_some_and(|snapshot| matches(&snapshot.path))
            || outer_tab
                .dual_panel_tabs
                .as_ref()
                .is_some_and(|panel_tabs| {
                    panel_tabs
                        .left
                        .tabs
                        .iter()
                        .chain(panel_tabs.right.tabs.iter())
                        .any(|tab| matches(&tab.snapshot.path))
                })
    })
}

fn is_live_panel_tab(
    is_active_workspace: bool,
    dual_panel_enabled: bool,
    focused_panel: crate::app::dual_panel::ActivePanel,
    physical_panel: crate::app::dual_panel::ActivePanel,
    tab_index: usize,
    active_tab_index: usize,
) -> bool {
    is_active_workspace
        && if dual_panel_enabled {
            tab_index == active_tab_index
        } else {
            physical_panel == focused_panel && tab_index == active_tab_index
        }
}

fn should_invalidate_panel_tab_listing(
    panel_path: &str,
    is_live_tab: bool,
    path_matches: &mut impl FnMut(&str) -> bool,
) -> bool {
    !is_live_tab && path_matches(panel_path)
}

fn invalidate_snapshot_listing(snapshot: &mut PanelSnapshot) {
    snapshot
        .miller_columns
        .invalidate(Path::new(&snapshot.path));

    if snapshot.items.is_empty()
        && snapshot.all_items.is_empty()
        && snapshot.loaded_path.is_empty()
        && !snapshot.items_snapshot_compact
        && snapshot.total_items == 0
        && !snapshot.is_loading_folder
        && !snapshot.pending_items_rebuild
        && !snapshot.inactive_final_items_rebuild_pending
        && snapshot.stale_items_snapshot.is_none()
        && snapshot.folder_load_error.is_none()
        && snapshot.renaming_state.is_none()
        && !snapshot.focus_rename
    {
        return;
    }

    discard_snapshot_listing(snapshot);
}

fn discard_snapshot_listing(snapshot: &mut PanelSnapshot) {
    // A saved copy can still share the token now used for a newer live load.
    let generation = crate::app::operations::folder_loading::allocate_folder_load_generation();
    let _ = snapshot.folder_load_generation.compare_exchange(
        snapshot.generation,
        generation,
        Ordering::Relaxed,
        Ordering::Relaxed,
    );
    snapshot.generation = generation;
    snapshot.folder_load_generation =
        Arc::new(std::sync::atomic::AtomicUsize::new(snapshot.generation));

    snapshot.items = Arc::new(Vec::new());
    snapshot.all_items = Arc::new(Vec::new());
    snapshot.items_revision = snapshot.items_revision.wrapping_add(1);
    snapshot.items_snapshot_compact = false;
    snapshot.total_items = 0;
    snapshot.listing_dirty_version = None;
    snapshot.is_loading_folder = false;
    snapshot.folder_load_error = None;
    snapshot.loaded_path.clear();
    snapshot.pending_all_items_clear = false;
    snapshot.hold_visible_items_until_load_complete = false;
    snapshot.pending_items_rebuild = false;
    snapshot.pending_items_count = 0;
    snapshot.inactive_final_items_rebuild_pending = false;
    snapshot.stale_items_snapshot = None;
    snapshot.renaming_state = None;
    snapshot.focus_rename = false;

    snapshot.selected_item = None;
    snapshot.selected_file = None;
    snapshot.multi_selection.clear();
    snapshot.selection_anchor = None;
    snapshot.rectangle_selection_state = None;
    snapshot.selected_thumbnail = None;
    snapshot.selected_metadata = None;
    snapshot.selected_gif = None;
    snapshot.scroll_to_selected = false;
    snapshot.visible_index_range = None;
    snapshot.visible_paths_cache.clear();
    snapshot.visible_group_paths.clear();
    snapshot.visible_range_cached = None;
    snapshot.group_projection = Arc::new(Default::default());
}

pub(super) fn invalidate_cached_panel_tab_listings(
    app: &mut ImageViewerApp,
    normalized_folder: &str,
) {
    let folder_key = normalize_tag_path_key(Path::new(normalized_folder));
    invalidate_cached_panel_tab_listings_matching(app, |panel_path| {
        panel_path_matches_folder(panel_path, &folder_key)
    });
}

pub(super) fn invalidate_cached_panel_tab_listings_for_paths(
    app: &mut ImageViewerApp,
    paths: &[PathBuf],
) {
    let normalized_paths: HashSet<_> = paths
        .iter()
        .map(|path| normalize_panel_path(path))
        .collect();
    if normalized_paths.is_empty() {
        return;
    }

    invalidate_cached_panel_tab_listings_matching(app, |panel_path| {
        normalized_paths.contains(&tab_listing_key(panel_path))
    });
}

/// Overflow has no trustworthy list of affected folders. Retire stored
/// listings once and leave the two visible panes to the debounced reload.
#[cfg(feature = "notify-watcher")]
fn invalidate_stored_listings_after_overflow(
    tabs: &mut crate::tabs::TabManager,
    dual_panel_enabled: bool,
    focused_panel: crate::app::dual_panel::ActivePanel,
) -> HashSet<PathBuf> {
    let mut paths = HashSet::new();
    invalidate_stored_listings(tabs, dual_panel_enabled, focused_panel, |path| {
        if !is_filesystem_panel_path(path) {
            return false;
        }
        paths.insert(tab_listing_path(path).into_owned());
        true
    });
    paths
}

#[cfg(feature = "notify-watcher")]
pub(super) fn invalidate_all_inactive_panel_tab_listings(app: &mut ImageViewerApp) {
    let paths = invalidate_stored_listings_after_overflow(
        &mut app.tab_manager,
        app.dual_panel_enabled,
        app.dual_panel_active,
    );
    for path in &paths {
        app.invalidate_listing_storage(path, false);
        app.invalidate_folder_size_cache(path);
    }
}

fn invalidate_cached_panel_tab_listings_matching(
    app: &mut ImageViewerApp,
    path_matches: impl FnMut(&str) -> bool,
) {
    invalidate_stored_listings(
        &mut app.tab_manager,
        app.dual_panel_enabled,
        app.dual_panel_active,
        path_matches,
    );
}

fn discard_outer_listing(tab: &mut crate::tabs::TabState) {
    tab.items = Arc::default();
    tab.all_items = Arc::default();
    tab.items_snapshot_compact = false;
    tab.items_revision = tab.items_revision.wrapping_add(1);
    tab.group_projection = Arc::default();
    tab.total_items = 0;
    tab.listing_dirty_version = None;
    tab.pending_items_rebuild = false;
    tab.pending_items_count = 0;
    tab.inactive_final_items_rebuild_pending = false;
}

fn invalidate_stored_listings(
    tabs: &mut crate::tabs::TabManager,
    dual_panel_enabled: bool,
    focused_panel: crate::app::dual_panel::ActivePanel,
    mut path_matches: impl FnMut(&str) -> bool,
) {
    let active = tabs.active().id;
    for tab in &mut tabs.tabs {
        if tab.id != active && path_matches(&tab.path) {
            discard_outer_listing(tab);
        }
    }
    visit_cached_panel_tabs(
        tabs,
        dual_panel_enabled,
        focused_panel,
        path_matches,
        invalidate_snapshot_listing,
    );
}

pub(super) fn visit_cached_panel_tabs(
    tabs: &mut crate::tabs::TabManager,
    dual_panel_enabled: bool,
    focused_panel: crate::app::dual_panel::ActivePanel,
    mut path_matches: impl FnMut(&str) -> bool,
    mut visit: impl FnMut(&mut PanelSnapshot),
) {
    let active_workspace_id = tabs.active().id;
    for outer_tab in &mut tabs.tabs {
        let is_active_workspace = outer_tab.id == active_workspace_id;
        if let Some(snapshot) = outer_tab.dual_panel_inactive_state.as_mut() {
            let is_live_snapshot = is_active_workspace && dual_panel_enabled;
            if should_invalidate_panel_tab_listing(
                &snapshot.path,
                is_live_snapshot,
                &mut path_matches,
            ) {
                visit(snapshot);
            }
        }

        if let Some(panel_tabs) = outer_tab.dual_panel_tabs.as_mut() {
            for (physical_panel, panel) in [
                (
                    crate::app::dual_panel::ActivePanel::Left,
                    &mut panel_tabs.left,
                ),
                (
                    crate::app::dual_panel::ActivePanel::Right,
                    &mut panel_tabs.right,
                ),
            ] {
                for (index, panel_tab) in panel.tabs.iter_mut().enumerate() {
                    let is_live_tab = is_live_panel_tab(
                        is_active_workspace,
                        dual_panel_enabled,
                        focused_panel,
                        physical_panel,
                        index,
                        panel.active_tab,
                    );
                    if should_invalidate_panel_tab_listing(
                        &panel_tab.snapshot.path,
                        is_live_tab,
                        &mut path_matches,
                    ) {
                        visit(&mut panel_tab.snapshot);
                    }
                }
            }
        }
    }
}

#[cfg(all(test, feature = "notify-watcher"))]
mod overflow_tests;

#[cfg(test)]
mod tests {
    use super::{
        is_live_panel_tab, panel_path_matches_folder, should_invalidate_panel_tab_listing,
    };
    use crate::app::dual_panel::ActivePanel;
    use crate::app::state::ImageViewerApp;
    use std::path::Path;

    #[test]
    fn inner_panel_folder_matching_normalizes_case_and_trailing_separator() {
        let normalized =
            ImageViewerApp::normalize_for_match(Path::new(r"C:\Users\user\Documents\Project"));

        assert!(panel_path_matches_folder(
            r"c:\users\user\documents\project\",
            &normalized
        ));
        assert!(panel_path_matches_folder(
            "C:/Users/user/Documents/Project/",
            &normalized
        ));
        assert!(!panel_path_matches_folder(
            r"C:\Users\user\Documents\Project 2",
            &normalized
        ));
        assert!(panel_path_matches_folder(
            r"C:\Temp\Folder.ext\",
            r"c:\temp\folder.ext"
        ));
        assert!(!panel_path_matches_folder(r"C:\", "C:"));
    }

    #[test]
    fn watcher_invalidation_preserves_the_live_tab_and_matches_inactive_tabs() {
        let normalized = ImageViewerApp::normalize_for_match(Path::new(r"C:\Temp\Folder"));

        assert!(is_live_panel_tab(
            true,
            true,
            ActivePanel::Left,
            ActivePanel::Left,
            0,
            0,
        ));
        assert!(is_live_panel_tab(
            true,
            true,
            ActivePanel::Left,
            ActivePanel::Right,
            0,
            0,
        ));
        assert!(!is_live_panel_tab(
            true,
            true,
            ActivePanel::Left,
            ActivePanel::Left,
            1,
            0,
        ));
        let mut matches_folder = |path: &str| panel_path_matches_folder(path, &normalized);
        assert!(!should_invalidate_panel_tab_listing(
            r"C:\Temp\Folder",
            true,
            &mut matches_folder,
        ));
        assert!(should_invalidate_panel_tab_listing(
            r"C:\Temp\Folder",
            false,
            &mut matches_folder,
        ));
        assert!(!should_invalidate_panel_tab_listing(
            r"C:\Temp\Other",
            false,
            &mut matches_folder,
        ));
    }

    #[test]
    fn single_panel_mode_only_preserves_the_focused_panel_tab() {
        assert!(is_live_panel_tab(
            true,
            false,
            ActivePanel::Right,
            ActivePanel::Right,
            1,
            1,
        ));
        assert!(!is_live_panel_tab(
            true,
            false,
            ActivePanel::Right,
            ActivePanel::Left,
            1,
            1,
        ));
        assert!(!is_live_panel_tab(
            false,
            false,
            ActivePanel::Right,
            ActivePanel::Right,
            1,
            1,
        ));
    }

    #[test]
    fn tag_changes_invalidate_hidden_copies_but_preserve_both_visible_panes() {
        let affected = crate::domain::special_paths::tag_view_path(1);
        let unrelated = crate::domain::special_paths::tag_view_path(2);
        let mut matches_tag = |path: &str| panel_path_matches_folder(path, &affected);
        for physical_panel in [ActivePanel::Left, ActivePanel::Right] {
            for is_current_workspace in [false, true] {
                for index in [0, 1] {
                    let is_live = is_live_panel_tab(
                        is_current_workspace,
                        true,
                        ActivePanel::Left,
                        physical_panel,
                        index,
                        0,
                    );
                    assert_eq!(
                        should_invalidate_panel_tab_listing(&affected, is_live, &mut matches_tag),
                        !is_current_workspace || index != 0,
                    );
                    assert!(!should_invalidate_panel_tab_listing(
                        &unrelated,
                        is_live,
                        &mut matches_tag,
                    ));
                }
            }
        }
    }
}
