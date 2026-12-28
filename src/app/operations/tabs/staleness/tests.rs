use super::super::reload::inactive_panel_needs_load;
use super::{check_listing, ListingCheck};
use crate::app::operations::folder_loading::tab_listing_path;
use crate::app::state::{FolderLoadError, FolderLoadErrorKind};
use crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry;
use crate::tabs::{test_panel_snapshot, TabState};
use std::path::Path;

#[test]
fn inner_and_outer_drive_tabs_check_the_version_observed_at_the_root() {
    let registry = DirectoryDirtyRegistry::new();
    let root = Path::new(r"D:\");
    let short = Path::new("D:");
    let first = registry.mark_dirty(root);
    let observed = registry.observe(root).version();
    let mut panel = test_panel_snapshot("D:");
    panel.pending_items_rebuild = true;
    panel.listing_dirty_version = observed;
    let mut outer = TabState::new_at_path(1, "D:");
    outer.pending_items_rebuild = true;
    outer.listing_dirty_version = observed;

    let unrelated = registry.mark_dirty(short);
    assert!(!inactive_panel_needs_load(&panel, &registry));
    let views = [
        (panel.path.as_str(), panel.pending_listing_version()),
        (
            outer.path.as_str(),
            outer
                .listing_dirty_version
                .filter(|_| outer.pending_items_rebuild),
        ),
    ];
    for (view, pending) in views {
        let current = registry.version(&tab_listing_path(view));
        assert_eq!(current, Some(first));
        assert_eq!(
            check_listing(current, pending, true, false),
            ListingCheck::Reuse
        );
        assert_eq!(
            check_listing(current, None, false, false),
            ListingCheck::Reload
        );
    }
    let next = registry.mark_dirty(root);
    assert!(inactive_panel_needs_load(&panel, &registry));
    for (view, pending) in views {
        let current = registry.version(&tab_listing_path(view));
        assert_eq!(current, Some(next));
        assert_eq!(
            check_listing(current, pending, false, true),
            ListingCheck::Reload
        );
    }
    assert_eq!(registry.version(short), Some(unrelated));
    assert_eq!(registry.version(&tab_listing_path("D:folder")), None);
}

#[test]
fn reentry_during_publication_reuses_only_the_change_covered_by_the_scan() {
    let mut panel = test_panel_snapshot(r"C:\Folder");
    let folder = Path::new(r"C:\Folder");
    let registry = DirectoryDirtyRegistry::new();
    let first = registry.mark_dirty(folder);
    panel.listing_dirty_version = registry.observe(folder).version();
    panel.pending_items_rebuild = true;
    let pending = panel.pending_listing_version();
    assert_eq!(pending, Some(first));

    // Focus and a final empty folder only check the dirty registry. A stored
    // non-empty tab would normally also probe the cache or search service.
    for probe in [false, true] {
        assert_eq!(
            check_listing(registry.version(folder), pending, probe, false),
            ListingCheck::Reuse
        );
    }
    assert_eq!(registry.version(folder), Some(first));
    let next = registry.mark_dirty(folder);
    assert!(!registry.clear_dirty_if_version(folder, pending));
    for probe in [false, true] {
        assert_eq!(
            check_listing(registry.version(folder), pending, probe, true),
            ListingCheck::Reload
        );
    }
    assert_eq!(registry.version(folder), Some(next));
}

#[test]
fn transfer_cooldown_only_suppresses_recent_change_probes_for_the_pending_scan() {
    assert_eq!(
        check_listing(None, Some(7), true, true),
        ListingCheck::Reuse
    );
    assert_eq!(
        check_listing(None, Some(7), true, false),
        ListingCheck::Probe
    );
    assert_eq!(check_listing(None, None, true, true), ListingCheck::Probe);
    assert_eq!(
        check_listing(Some(7), None, false, true),
        ListingCheck::Reload
    );
}

#[test]
fn partial_failed_and_invalidated_tabs_cannot_acknowledge_their_dirty_marker() {
    let mut panel = test_panel_snapshot(r"C:\Folder");
    panel.listing_dirty_version = Some(7);
    panel.is_loading_folder = true;
    panel.pending_items_rebuild = true;
    assert_eq!(panel.pending_listing_version(), None);
    panel.is_loading_folder = false;
    panel.folder_load_error = Some(FolderLoadError {
        path: panel.path.clone().into(),
        kind: FolderLoadErrorKind::AccessDenied,
        message: None,
        grant_target: None,
    });
    assert_eq!(panel.pending_listing_version(), None);
    panel.redirect_to_history_current();
    assert_eq!(panel.pending_listing_version(), None);
    assert!(panel.needs_listing_on_restore());
}
