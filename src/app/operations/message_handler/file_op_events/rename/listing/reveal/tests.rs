use super::super::super::row;
use super::super::Change;
use super::*;
use crate::app::dual_panel::PanelSnapshot;
use crate::tabs::{test_panel_snapshot, DualPanelTabs};

const FOLDER: &str = r"C:\Folder";
const OLD: &str = r"C:\Folder\old.txt";
const NEW: &str = r"C:\Folder\new.txt";

fn focused(name: &str) -> PanelSnapshot {
    let mut panel = test_panel_snapshot(FOLDER);
    let file = row(Path::new(FOLDER).join(name));
    panel.multi_selection.insert(file.path.clone());
    panel.selected_file = Some(file);
    panel
}

fn submit(ctx: &egui::Context, view: ViewId, panel: &PanelSnapshot, old: &str) {
    submit_with_state(ctx, view, panel, old, true);
}

fn submit_with_state(
    ctx: &egui::Context,
    view: ViewId,
    panel: &PanelSnapshot,
    old: &str,
    sent_alone: bool,
) {
    let reveal = capture(
        view,
        &panel.path,
        &Rename::new(Path::new(old), "new.txt"),
        panel.selected_file.as_ref(),
        &panel.multi_selection,
    );
    with_requests(ctx, |r| {
        r.submit(view, old.into(), "new.txt".into(), reveal, sent_alone)
    });
}

fn receive(ctx: &egui::Context, view: ViewId, panel: &mut PanelSnapshot, old: &str) {
    let rename = Rename::new(Path::new(old), "new.txt");
    worker_completed(ctx, &rename, true, |r| {
        r.view != view
            || r.unchanged(
                &panel.path,
                panel.selected_file.as_ref(),
                &panel.multi_selection,
                |p| rename.matches(p),
            )
    });
    rename.update_selection(
        &mut panel.selected_file,
        &mut panel.multi_selection,
        Some(Path::new(NEW)),
    );
}

fn record(ctx: &egui::Context, old: &str, new: &str) -> Option<ViewId> {
    with_requests(ctx, |requests| {
        requests.confirm(Path::new(old), Path::new(new))
    })
}

fn take(ctx: &egui::Context, view: ViewId, panel: &PanelSnapshot) -> Option<PathBuf> {
    take_request(
        ctx,
        view,
        &panel.path,
        panel.selected_file.as_ref(),
        &panel.multi_selection,
    )
    .map(|request| request.target)
}

#[test]
fn a_focus_swap_before_completion_keeps_the_physical_sender() {
    let ctx = egui::Context::default();
    let mut left = focused("old.txt");
    let right = test_panel_snapshot(FOLDER);
    let mut tab = TabState::new_at_path(1, FOLDER);
    tab.dual_panel_tabs = Some(DualPanelTabs::new(left.clone(), right.clone()));
    let origin = view_id(&tab, ActivePanel::Left, false);
    let other = view_id(&tab, ActivePanel::Right, false);
    submit(&ctx, origin, &left, r"\\?\c:\folder\old.txt");
    let inactive = view_id(&tab, ActivePanel::Right, true);
    assert_eq!(inactive, origin);
    receive(&ctx, inactive, &mut left, OLD);
    assert_eq!(left.selected_file.as_ref().unwrap().path, Path::new(NEW));
    assert!(left.multi_selection.contains(Path::new(NEW)));
    assert!(take(&ctx, origin, &left).is_none());
    assert_eq!(record(&ctx, OLD, OLD), None);
    assert_eq!(record(&ctx, OLD, r"C:\Other\new.txt"), None);
    assert_eq!(record(&ctx, OLD, NEW), Some(origin));
    assert_eq!(record(&ctx, OLD, NEW), None);
    finish_operations(&ctx, &[tab]);
    assert!(take(&ctx, other, &right).is_none());
    assert_eq!(take(&ctx, origin, &left), Some(NEW.into()));
    assert!(take(&ctx, origin, &left).is_none());
}

#[test]
fn only_the_unchanged_sender_can_explain_a_canonicalized_parent_after_a_focus_swap() {
    let ctx = egui::Context::default();
    let mut left = focused("old.txt");
    let right = test_panel_snapshot(r"C:\FOLDER");
    let mut tab = TabState::new_at_path(1, FOLDER);
    tab.dual_panel_tabs = Some(DualPanelTabs::new(left.clone(), right.clone()));
    let origin = view_id(&tab, ActivePanel::Left, false);
    submit(&ctx, origin, &left, OLD);
    let old = r"\\?\c:\folder\old.txt";
    let new = r"\\?\c:\folder\new.txt";
    let rename = Rename::new(Path::new(old), "new.txt");
    let sender = worker_completed(&ctx, &rename, true, |r| {
        r.unchanged(
            &left.path,
            left.selected_file.as_ref(),
            &left.multi_selection,
            |p| rename.matches(p),
        )
    });
    let active = view_id(&tab, ActivePanel::Right, false);
    let inactive = view_id(&tab, ActivePanel::Right, true);
    assert_eq!(sender, Some(inactive));
    assert_eq!(
        rename.panel_change(&right.path, true, sender == Some(active)),
        Change::Revalidate
    );
    assert_eq!(
        rename.panel_change(&left.path, true, sender == Some(inactive)),
        Change::Rename
    );
    assert!(rename.update_selection(
        &mut left.selected_file,
        &mut left.multi_selection,
        Some(Path::new(NEW)),
    ));
    assert_eq!(record(&ctx, old, new), Some(origin));
    assert!(take(&ctx, active, &right).is_none());
    assert_eq!(take(&ctx, inactive, &left), Some(NEW.into()));
}

#[test]
fn a_sibling_submission_or_an_overlapping_operation_cannot_authorize_an_alias() {
    let view = view_id(&TabState::new_at_path(1, FOLDER), ActivePanel::Left, false);
    let old = r"C:\folder\old.txt";
    let new = r"C:\folder\new.txt";
    let rename = Rename::new(Path::new(old), "new.txt");
    for panel in [test_panel_snapshot(FOLDER), focused("old.txt")] {
        for (submitted, sent_alone, single) in
            [(old, true, true), (OLD, true, false), (OLD, false, true)]
        {
            let ctx = egui::Context::default();
            submit_with_state(&ctx, view, &panel, submitted, sent_alone);
            assert_eq!(worker_completed(&ctx, &rename, single, |_| true), None);
            assert_eq!(record(&ctx, old, new), None);
            assert!(take(&ctx, view, &panel).is_none());
        }
    }
}

#[test]
fn empty_duplicate_workspace_and_inner_tab_cannot_adopt_the_request() {
    let ctx = egui::Context::default();
    let mut panel = test_panel_snapshot(FOLDER);
    let mut tab = TabState::new_at_path(1, FOLDER);
    let side = ActivePanel::Left;
    tab.dual_panel_tabs = Some(DualPanelTabs::new(panel.clone(), panel.clone()));
    let origin = view_id(&tab, side, false);
    submit(&ctx, origin, &panel, OLD);

    let mut duplicate = tab.clone();
    duplicate.id = 2;
    let other = view_id(&duplicate, side, false);
    receive(&ctx, other, &mut panel, OLD);
    let tabs = tab.dual_panel_tabs.as_mut().unwrap();
    tabs.add_tab(side, panel.clone()).unwrap();
    assert_eq!(record(&ctx, OLD, NEW), Some(origin));
    assert!(take(&ctx, other, &panel).is_none());
    assert!(take(&ctx, view_id(&tab, side, false), &panel).is_none());
    tab.dual_panel_tabs
        .as_mut()
        .unwrap()
        .panel_mut(side)
        .select(0);
    assert_eq!(
        take(&ctx, view_id(&tab, side, false), &panel),
        Some(NEW.into())
    );
}

#[test]
fn invalidated_outer_tab_can_reveal_only_if_its_saved_selection_still_matched() {
    for cleared in [false, true] {
        let ctx = egui::Context::default();
        let mut tab = TabState::new_at_path(1, FOLDER);
        let view = view_id(&tab, tab.dual_panel_active, false);
        let original = focused("old.txt");
        submit(&ctx, view, &original, OLD);
        if !cleared {
            tab.selected_file = original.selected_file;
            tab.multi_selection = original.multi_selection;
        }
        let rename = Rename::new(Path::new(OLD), "new.txt");
        worker_completed(&ctx, &rename, true, |r| {
            r.saved_origin(std::slice::from_ref(&tab), &rename)
        });
        assert_eq!(record(&ctx, OLD, NEW), (!cleared).then_some(view));
        tab.clear_stored_listing_selection();
        let target = take_request(
            &ctx,
            view,
            &tab.path,
            tab.selected_file.as_ref(),
            &tab.multi_selection,
        );
        assert_eq!(target.is_some(), !cleared);
    }
}

#[test]
fn clear_or_ctrl_click_before_completion_cannot_be_recaptured_as_empty() {
    let tab = TabState::new_at_path(1, FOLDER);
    let view = view_id(&tab, ActivePanel::Right, true);
    let original = focused("old.txt");
    let mut ctrl = original.clone();
    ctrl.multi_selection.clear();
    for mut changed in [test_panel_snapshot(FOLDER), ctrl, focused("other.txt")] {
        let ctx = egui::Context::default();
        submit(&ctx, view, &original, OLD);
        let selection = changed.multi_selection.clone();
        receive(&ctx, view, &mut changed, OLD);
        assert_eq!(changed.multi_selection, selection);
        assert_eq!(record(&ctx, OLD, NEW), None);
        assert!(take(&ctx, view, &changed).is_none());
        assert!(take(&ctx, view, &focused("new.txt")).is_none());
    }
}

#[test]
fn a_new_focus_clear_ctrl_click_or_multi_selection_cancels_the_reveal() {
    let ctx = egui::Context::default();
    let view = view_id(&TabState::new_at_path(1, FOLDER), ActivePanel::Left, false);
    let original = focused("new.txt");
    let mut ctrl = original.clone();
    ctrl.multi_selection.clear();
    let mut multi = original.clone();
    multi
        .multi_selection
        .insert(Path::new(FOLDER).join("other.txt"));
    for changed in [
        focused("other.txt"),
        test_panel_snapshot(FOLDER),
        ctrl,
        multi,
    ] {
        let mut before = focused("old.txt");
        submit(&ctx, view, &before, OLD);
        receive(&ctx, view, &mut before, OLD);
        assert_eq!(record(&ctx, OLD, NEW), Some(view));
        assert!(take(&ctx, view, &changed).is_none());
        assert!(take(&ctx, view, &original).is_none());
    }
}

#[test]
fn an_initially_empty_selection_may_reveal_only_in_the_original_folder() {
    let ctx = egui::Context::default();
    let view = view_id(&TabState::new_at_path(1, FOLDER), ActivePanel::Left, false);
    let mut empty = test_panel_snapshot(FOLDER);
    submit(&ctx, view, &empty, OLD);
    receive(&ctx, view, &mut empty, OLD);
    assert_eq!(record(&ctx, OLD, NEW), Some(view));
    assert!(take(&ctx, view, &test_panel_snapshot(r"C:\Other")).is_none());
    assert!(take(&ctx, view, &empty).is_none());
}

#[test]
fn repeated_pairs_are_ambiguous_until_finished_and_a_retry_has_its_own_origin() {
    let ctx = egui::Context::default();
    let tab = TabState::new_at_path(1, FOLDER);
    let a = view_id(&tab, ActivePanel::Left, false);
    let b = view_id(&tab, ActivePanel::Right, false);
    let mut empty = test_panel_snapshot(FOLDER);
    submit(&ctx, a, &empty, OLD);
    submit(&ctx, b, &empty, OLD);
    receive(&ctx, b, &mut empty, OLD);
    assert_eq!(record(&ctx, OLD, NEW), None);
    assert!(take(&ctx, a, &empty).is_none());
    assert!(take(&ctx, b, &empty).is_none());
    finish_operations(&ctx, std::slice::from_ref(&tab));

    // A failure can have no path-bearing event at all.
    submit(&ctx, a, &empty, OLD);
    finish_operations(&ctx, &[tab]);
    submit(&ctx, b, &empty, OLD);
    assert_eq!(record(&ctx, OLD, NEW), None);
    receive(&ctx, b, &mut empty, OLD);
    assert_eq!(record(&ctx, r"C:\Folder\other.txt", NEW), None);
    assert_eq!(record(&ctx, OLD, NEW), Some(b));
    assert!(take(&ctx, a, &empty).is_none());
    assert_eq!(take(&ctx, b, &empty), Some(NEW.into()));
}

#[test]
fn an_unregistered_or_superseded_source_cannot_claim_the_same_destination() {
    let ctx = egui::Context::default();
    let view = view_id(&TabState::new_at_path(1, FOLDER), ActivePanel::Left, false);
    let mut panel = test_panel_snapshot(FOLDER);
    receive(&ctx, view, &mut panel, OLD);
    assert_eq!(record(&ctx, OLD, NEW), None);

    let other = r"C:\Folder\other.txt";
    submit(&ctx, view, &panel, OLD);
    submit(&ctx, view, &panel, other);
    receive(&ctx, view, &mut panel, other);
    receive(&ctx, view, &mut panel, OLD);
    assert_eq!(record(&ctx, OLD, NEW), None);
    assert!(take(&ctx, view, &panel).is_none());
    assert_eq!(record(&ctx, other, NEW), Some(view));
    assert_eq!(take(&ctx, view, &panel), Some(NEW.into()));
}

#[test]
fn organizer_cannot_confirm_the_worker_or_replace_a_different_selection() {
    let ctx = egui::Context::default();
    let view = view_id(&TabState::new_at_path(1, FOLDER), ActivePanel::Left, false);
    let mut empty = test_panel_snapshot(FOLDER);
    let target = Path::new(NEW);
    let local = |panel: &PanelSnapshot| {
        capture(
            view,
            FOLDER,
            &Rename::new(target, "new.txt"),
            panel.selected_file.as_ref(),
            &panel.multi_selection,
        )
    };
    submit(&ctx, view, &empty, OLD);
    assert!(!queue_organizer(&ctx, local(&empty)));
    assert_eq!(record(&ctx, OLD, NEW), None);
    receive(&ctx, view, &mut empty, OLD);
    assert!(!queue_organizer(&ctx, local(&empty)));
    assert!(take(&ctx, view, &empty).is_none());
    assert_eq!(record(&ctx, OLD, NEW), Some(view));
    assert!(!queue_organizer(&ctx, local(&empty)));
    assert_eq!(take(&ctx, view, &empty), Some(NEW.into()));
    assert!(!queue_organizer(&ctx, local(&focused("other.txt"))));
    assert!(queue_organizer(&ctx, local(&focused("new.txt"))));
    assert_eq!(take(&ctx, view, &focused("new.txt")), Some(NEW.into()));
}
