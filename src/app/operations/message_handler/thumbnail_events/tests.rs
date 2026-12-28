use super::defer_inactive_items_rebuild;
use super::failure::{clear_failed_selection, matches_load_path, retire_failed_load};
use super::timeout::{pause, resume, retain_live, stalled};
use crate::app::operations::folder_loading::allocate_folder_load_generation;
use crate::domain::file_entry::FileEntry;
use crate::tabs::test_panel_snapshot;
use crate::ui::views::rectangle_selection::{RectangleSelectionState, RectangleSelectionView};
use eframe::egui;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

#[test]
fn inactive_folder_keeps_small_previews_and_waits_for_the_end_of_large_listings() {
    for count in [0, 255, 256] {
        assert!(!defer_inactive_items_rebuild("C:", count, true, false));
        assert!(defer_inactive_items_rebuild("C:", count, true, true));
    }
    for count in [257, 1024] {
        for hold in [false, true] {
            assert!(defer_inactive_items_rebuild("C:", count, true, hold));
            assert!(!defer_inactive_items_rebuild("C:", count, false, hold));
        }
    }
}

#[test]
fn inactive_virtual_views_defer_only_while_holding_visible_items_during_load() {
    use crate::domain::special_paths::{
        search_view_path, tag_view_path, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID,
    };

    for path in [
        "",
        COMPUTER_VIEW_ID,
        RECYCLE_BIN_VIEW_ID,
        &tag_view_path(1),
        &search_view_path(1, "C:"),
    ] {
        assert!(!defer_inactive_items_rebuild(path, 257, true, false));
        assert!(defer_inactive_items_rebuild(path, 257, true, true));
        assert!(!defer_inactive_items_rebuild(path, 257, false, true));
    }
}

#[test]
fn failures_match_the_drive_root_used_by_the_job_only_for_a_bare_drive() {
    for reported in [r"C:\", "c:/", r"\\?\c:\", "C:"] {
        assert!(matches_load_path(Path::new("C:"), Path::new(reported)));
        assert!(matches_load_path(Path::new(reported), Path::new("C:")));
    }
    for other in [r"D:\", r"C:\Data", "C:Data"] {
        assert!(!matches_load_path(Path::new(other), Path::new(r"C:\")));
    }
    assert!(!matches_load_path(
        Path::new("C:Data"),
        Path::new(r"C:\Data")
    ));
}

#[test]
fn timeout_waits_for_queue_drain_and_tracks_each_panels_last_progress() {
    let start = Instant::now();
    let mut last = start;
    for seconds in [25, 50, 75, 100] {
        let frame = start + Duration::from_secs(seconds);
        assert!(!stalled(true, last, frame, false));
        last = frame;
    }
    // On resume the frame budget can run out before either panel's final marker.
    let wake = last + Duration::from_secs(90);
    assert!(!stalled(true, last, wake, true));
    assert!(!stalled(true, start, wake, true));
    // One panel has progressed, the other is genuinely idle.
    assert!(!stalled(true, wake, wake, false));
    assert!(stalled(true, start, wake, false));
    assert!(!stalled(false, start, wake, false));
}

#[test]
fn timed_out_prefix_is_private_to_the_live_generation_until_even_a_late_end_marker() {
    let ctx = egui::Context::default();
    let root = tempfile::tempdir().unwrap();
    let rows = Arc::new(vec![FileEntry::from_path(
        root.path().join("file.txt"),
        false,
    )]);
    let mut left = test_panel_snapshot("folder");
    let mut right = test_panel_snapshot("folder");
    for panel in [&mut left, &mut right] {
        panel.generation = allocate_folder_load_generation();
        panel.all_items = rows.clone();
        pause(&ctx, panel.generation, &mut panel.all_items, false);
        panel.compact_for_storage();
        panel.restore_from_storage();
        assert!(panel.items.is_empty() && panel.all_items.is_empty());
    }
    // A split gets its own generation. Changing focus keeps both old streams.
    assert!(resume(&ctx, allocate_folder_load_generation()).is_none());
    retain_live(&ctx, right.generation, Some(left.generation));
    let prefix = resume(&ctx, left.generation).unwrap();
    assert!(Arc::ptr_eq(&prefix, &rows));
    assert!(resume(&ctx, left.generation).is_none());
    // Leaving the workspace abandons the remaining prefix.
    retain_live(&ctx, allocate_folder_load_generation(), None);
    assert!(resume(&ctx, right.generation).is_none());

    // A slow first read has no prefix: don't prepend the previous soft reload.
    let mut previous = rows;
    pause(&ctx, left.generation, &mut previous, true);
    assert!(resume(&ctx, left.generation).unwrap().is_empty());
}

#[test]
fn late_failure_rejects_queued_batches_and_rebuilds_only_for_the_failed_panel() {
    let root = tempfile::tempdir().unwrap();
    let file = FileEntry::from_path(root.path().join("file.txt"), false);
    let preview = egui::Context::default().load_texture(
        "preview",
        egui::ColorImage::filled([1, 1], egui::Color32::BLACK),
        Default::default(),
    );
    for failed_inactive in [false, true] {
        let mut active = test_panel_snapshot("folder");
        let mut inactive = test_panel_snapshot("folder");
        for panel in [&mut active, &mut inactive] {
            panel.generation = allocate_folder_load_generation();
            panel
                .folder_load_generation
                .store(panel.generation, Ordering::Relaxed);
            panel.inactive_final_items_rebuild_pending = true;
            panel.selected_item = Some(0);
            panel.selected_file = Some(file.clone());
            panel.multi_selection.insert(file.path.clone());
            panel.multi_selection.insert(root.path().join("other.txt"));
            panel.selection_anchor = Some(0);
            panel
                .miller_columns
                .set_selection_anchor(root.path(), &file.path);
            panel.rectangle_selection_state = Some(RectangleSelectionState::new(
                RectangleSelectionView::List,
                egui::Pos2::ZERO,
                panel.multi_selection.clone(),
                Default::default(),
                Default::default(),
                panel.generation,
            ));
            panel.scroll_to_selected = true;
            panel.selected_thumbnail = Some(preview.clone());
            panel.selected_metadata = Some((file.path.clone(), Default::default()));
            panel.renaming_state = Some((file.path.clone(), "new.txt".into()));
            panel.focus_rename = true;
            panel.search_query = "query".into();
            panel.active_tag_filter = Some(5);
            panel.sort_descending = true;
        }
        let (failed, other) = if failed_inactive {
            (&mut inactive, &active)
        } else {
            (&mut active, &inactive)
        };
        let old = failed.generation;
        let valid = other.generation;
        let mut active_request = 7;
        let mut active_in_flight = true;

        // The failure channel is read first, with both panes' batches still queued.
        let (tx, rx) = mpsc::channel();
        tx.send((old, 250)).unwrap();
        tx.send((valid, 20)).unwrap();
        tx.send((old, 0)).unwrap();
        retire_failed_load(
            &mut failed.generation,
            &failed.folder_load_generation,
            &mut failed.inactive_final_items_rebuild_pending,
            failed_inactive,
            &mut active_request,
            &mut active_in_flight,
        );
        clear_failed_selection!(failed);

        let accepted: Vec<_> = rx
            .try_iter()
            .filter(|(id, _)| *id == failed.generation || *id == other.generation)
            .collect();
        assert_eq!(accepted, [(valid, 20)]);
        assert_ne!(failed.generation, valid);
        assert_eq!(
            failed.folder_load_generation.load(Ordering::Relaxed),
            failed.generation
        );
        assert!(!failed.inactive_final_items_rebuild_pending);
        assert_eq!(other.folder_load_generation.load(Ordering::Relaxed), valid);
        assert!(other.inactive_final_items_rebuild_pending);
        assert_eq!(active_request, if failed_inactive { 7 } else { 8 });
        assert_eq!(active_in_flight, failed_inactive);

        // Cut and cross-panel transfers read multi_selection even with zero rows.
        assert!(failed.items.is_empty() && failed.multi_selection.is_empty());
        assert!(failed.selected_item.is_none() && failed.selected_file.is_none());
        assert!(failed.selection_anchor.is_none() && failed.rectangle_selection_state.is_none());
        assert!(failed.selected_thumbnail.is_none() && failed.selected_metadata.is_none());
        assert!(
            !failed.scroll_to_selected && !failed.focus_rename && failed.renaming_state.is_none()
        );
        let anchor = |panel: &crate::app::dual_panel::PanelSnapshot| {
            panel
                .miller_columns
                .selection_anchor_index(root.path(), std::slice::from_ref(&file))
        };
        assert_eq!(anchor(failed), None);
        assert_eq!(anchor(other), Some(0));
        assert_eq!(other.multi_selection.len(), 2);
        assert_eq!(other.selected_item, Some(0));
        assert_eq!(other.selected_file.as_ref().unwrap().path, file.path);
        assert_eq!(other.selection_anchor, Some(0));
        assert!(other.rectangle_selection_state.is_some() && other.scroll_to_selected);
        assert!(other.selected_thumbnail.is_some() && other.selected_metadata.is_some());
        assert!(other.focus_rename && other.renaming_state.is_some());
        for panel in [&*failed, other] {
            assert_eq!(panel.search_query, "query");
            assert_eq!(panel.active_tag_filter, Some(5));
            assert!(panel.sort_descending);
        }
    }
}
