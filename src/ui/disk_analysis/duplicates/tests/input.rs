use super::*;
use crate::app::disk_analysis_state::ResultsTab;
use crate::ui::disk_analysis::results_panel::render_results_panel;
use egui::Key;

fn panel(view: &mut View, events: Vec<Event>) {
    view.output = view.ctx.run_ui(view.input(events), |ui| {
        render_results_panel(&mut view.state, ui);
    });
}

fn results() -> View {
    let mut view = View::new();
    view.scan();
    view.state.results_tab = ResultsTab::Duplicates;
    view.state.results_height = 400.0;
    for _ in 0..2 {
        panel(&mut view, vec![]);
    }
    view
}

fn expanded_results() -> View {
    let mut view = results();
    let pos = view.rects(&t!("disk_analysis.dup_copies", count = 3))[0].center();
    for pressed in [true, false] {
        panel(&mut view, pointer(pos, pressed));
    }
    panel(&mut view, vec![]);
    view
}

#[test]
fn keyboard_read_mode_selection_closes_the_popup_without_starting_a_scan() {
    let mut view = View::new();
    view.frame(vec![]);
    let mode = read_mode_label(DuplicateReadMode::Conservative);
    let target = read_mode_label(DuplicateReadMode::Parallel);
    let combo = view.tab_to(&mode, View::frame);
    view.frame(key(Key::Enter));
    view.frame(vec![]);
    assert!(egui::ComboBox::is_open(&view.ctx, combo));
    view.tab_to(&target, View::frame);
    view.frame(key(Key::Enter));
    view.frame(vec![]);
    assert_eq!(view.state.duplicates.read_mode, DuplicateReadMode::Parallel);
    assert!(!egui::Popup::is_any_open(&view.ctx));
    assert_eq!(view.ctx.memory(|m| m.focused()), Some(combo));
    assert_eq!(view.state.duplicates.phase, DuplicatePhase::Idle);
}

#[test]
fn keyboard_opening_moves_focus_from_the_results_into_comparison() {
    let mut view = results();
    view.tab_to(&t!("disk_analysis.dup_compare"), panel);
    panel(&mut view, key(Key::Enter));
    panel(&mut view, vec![]);
    assert_eq!(view.state.duplicates.review.active_group, Some(0));
    let focused = view.ctx.memory(|m| m.focused()).unwrap();
    assert!(!egui::Popup::is_any_open(&view.ctx));
    panel(&mut view, key(Key::Enter));
    panel(&mut view, vec![]);
    assert!(egui::ComboBox::is_open(&view.ctx, focused));
    let first = t!(
        "disk_analysis.dup_review_copy_number",
        number = 1,
        total = 3
    );
    let selector = view.ctx.read_response(focused).unwrap();
    assert!(selector.rect.contains(view.rects(&first)[0].center()));
}

#[test]
fn enter_cannot_restart_a_search_behind_the_comparison() {
    let mut view = results();
    let report = view.state.duplicates.report.clone().unwrap();
    let start = view.tab_to(&t!("disk_analysis.dup_start"), panel);
    let pos = view.rects(&t!("disk_analysis.dup_compare"))[0].center();
    for pressed in [true, false] {
        panel(&mut view, pointer(pos, pressed));
    }
    for _ in 0..3 {
        panel(&mut view, vec![]);
    }
    // The comparison is non-modal. Focus can still reach the panel beneath it.
    view.ctx.memory_mut(|m| m.request_focus(start));
    panel(&mut view, vec![]);
    let hit = view.ctx.read_response(start).unwrap();
    assert_eq!(view.ctx.memory(|m| m.focused()), Some(start));
    assert_eq!(hit.layer_id.order, egui::Order::Background);
    assert_eq!(
        view.ctx.layer_id_at(hit.rect.center()).unwrap().order,
        egui::Order::Middle
    );
    panel(&mut view, key(Key::Enter));
    assert!(!view.state.duplicates.is_running());
    assert_eq!(view.state.duplicates.review.active_group, Some(0));
    assert!(Arc::ptr_eq(
        view.state.duplicates.report.as_ref().unwrap(),
        &report
    ));
}

#[test]
fn tab_reaches_groups_below_the_fold_in_a_short_panel() {
    let mut view = results();
    view.state.results_height = 135.0;
    for _ in 0..3 {
        panel(&mut view, vec![]);
    }
    let compare = t!("disk_analysis.dup_compare");
    assert!(view.rects(&compare).is_empty());
    let first = view.tab_to(&compare, panel);
    assert_ne!(view.tab_to(&compare, panel), first);
    panel(&mut view, key(Key::Enter));
    assert_eq!(view.state.duplicates.review.active_group, Some(1));
}

#[test]
fn tab_reaches_an_expanded_row_below_the_panel_and_shift_tab_returns() {
    let mut view = expanded_results();
    let report = view.state.duplicates.report.clone().unwrap();
    let members = &report.groups[0].members;
    view.state.results_height = 135.0;
    panel(&mut view, vec![]);
    let model = view.state.model.clone().unwrap();
    let row = |n: usize| model.path_of(members[n].idx);
    assert!(view.rects(&row(2)).is_empty());
    view.tab_to(&row(2), panel);
    let mut events = key(Key::Tab);
    for event in &mut events {
        if let Event::Key { modifiers, .. } = event {
            *modifiers = egui::Modifiers::SHIFT;
        }
    }
    panel(&mut view, events);
    for _ in 0..3 {
        panel(&mut view, vec![]);
    }
    panel(&mut view, key(Key::Enter));
    assert_eq!(view.state.selected, Some(members[1].idx));
}

#[test]
fn a_moved_group_button_cannot_start_loading_copies() {
    let mut view = results();
    let compare = t!("disk_analysis.dup_compare");
    let pos = view.rects(&compare)[0].center();
    panel(&mut view, pointer(pos, true));
    view.size.y -= 50.0;
    panel(&mut view, pointer(pos, false));
    assert!(view.rects(&compare)[0].bottom() < pos.y);
    assert_eq!(view.state.duplicates.review.active_group, None);
}

#[test]
fn moving_the_search_button_during_a_press_keeps_the_finished_report() {
    let mut view = results();
    let report = view.state.duplicates.report.clone().unwrap();
    let start = t!("disk_analysis.dup_start");
    let pos = view.rects(&start)[0].center();
    panel(&mut view, pointer(pos, true));
    view.size.y -= 50.0;
    panel(&mut view, pointer(pos, false));
    assert!(view.rects(&start)[0].bottom() < pos.y);
    assert!(!view.state.duplicates.is_running());
    assert!(Arc::ptr_eq(
        view.state.duplicates.report.as_ref().unwrap(),
        &report
    ));
}

#[test]
fn a_moved_row_does_not_select_the_previous_file() {
    let mut view = expanded_results();
    let pos = view.rects("file-0.bin")[0].center();
    panel(&mut view, pointer(pos, true));
    view.size.y -= ROW_HEIGHT;
    panel(&mut view, pointer(pos, false));
    assert!(view.rects("file-0.bin")[0].bottom() < pos.y);
    assert!(view.state.selected.is_none());
}

#[test]
fn a_moved_row_cannot_open_a_context_menu_for_the_previous_file() {
    let mut view = expanded_results();
    let pos = view.rects("file-0.bin")[0].center();
    for pressed in [true, false] {
        if !pressed {
            view.size.y -= ROW_HEIGHT;
        }
        panel(
            &mut view,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Secondary,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    panel(&mut view, vec![]);
    assert!(view.rects(&t!("disk_analysis.copy_path")).is_empty());
    assert!(!egui::Popup::is_any_open(&view.ctx));
}
