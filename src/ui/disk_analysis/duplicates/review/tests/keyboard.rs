use super::*;
use crate::ui::disk_analysis::duplicates::tests::key;
use egui::Key;

// Exercise the real scroll bounds but intercept actions before dispatch.
fn frame(view: &mut View, events: Vec<egui::Event>) -> Option<matrix::Action> {
    let mut action = None;
    view.output = view.ctx.run_ui(view.input(events), |ui| {
        let state = &mut view.state;
        ui.spacing_mut().item_spacing.y = 0.0;
        action = layout::body(ui, false, false, |ui| {
            matrix::render(
                ui,
                &mut state.duplicates.review,
                false,
                state.duplicates.report.as_ref().unwrap(),
                state.model.as_ref().unwrap(),
                false,
            )
        });
    });
    action
}

fn comparison() -> View {
    let mut view = View::new();
    view.scan();
    view.click(&t!("disk_analysis.dup_compare"), 0);
    view.finish();
    frame(&mut view, vec![]);
    frame(&mut view, vec![]);
    view
}

fn tab_to_delete(view: &mut View) -> egui::Id {
    view.tab_to(&t!("disk_analysis.dup_delete_file"), |view, events| {
        assert!(frame(view, events).is_none());
    })
}

#[test]
fn tab_reveals_the_focused_action_in_a_short_comparison() {
    let mut view = comparison();
    let delete = tab_to_delete(&mut view);
    view.ctx.memory_mut(|m| m.surrender_focus(delete));
    view.size.y = 300.0;
    frame(&mut view, vec![]);
    assert_eq!(tab_to_delete(&mut view), delete);
    assert!(matches!(
        frame(&mut view, key(Key::Enter)),
        Some(matrix::Action::Delete(_))
    ));
}

#[test]
fn enter_cannot_activate_a_delete_button_hidden_after_resizing() {
    let mut view = comparison();
    let delete = tab_to_delete(&mut view);
    assert!(matches!(
        frame(&mut view, key(Key::Enter)),
        Some(matrix::Action::Delete(_))
    ));
    assert_eq!(view.ctx.memory(|m| m.focused()), Some(delete));
    view.size.y = 300.0;
    let enter = key(Key::Enter);
    let action = frame(&mut view, vec![enter[0].clone()]);
    assert!(view.rects(&t!("disk_analysis.dup_delete_file")).is_empty());
    assert!(action.is_none());
    for _ in 0..3 {
        frame(&mut view, vec![]);
    }
    assert_eq!(view.rects(&t!("disk_analysis.dup_delete_file")).len(), 2);
    assert!(frame(&mut view, enter).is_none());
    assert!(matches!(
        frame(&mut view, key(Key::Enter)),
        Some(matrix::Action::Delete(_))
    ));
}

#[test]
fn tab_and_enter_in_the_same_frame_cannot_trigger_a_newly_focused_action() {
    let mut view = comparison();
    tab_to_delete(&mut view);
    let mut events = key(Key::Tab);
    events.extend(key(Key::Enter));
    assert!(frame(&mut view, events).is_none());
}

#[test]
fn keyboard_selection_closes_the_list_and_returns_focus_to_its_selector() {
    let mut view = View::new();
    let report = view.scan();
    view.click(&t!("disk_analysis.dup_compare"), 0);
    view.finish();
    let selector = view.ctx.memory(|m| m.focused()).unwrap();
    view.frame(key(Key::Enter));
    view.frame(vec![]);
    let idx = report.groups[0].members[2].idx;
    let name = &view.state.model.as_ref().unwrap().nodes[idx as usize].name;
    view.tab_to(&format!("3 · {name}"), View::frame);
    view.frame(key(Key::Enter));
    view.frame(vec![]);
    assert_eq!(
        view.state.duplicates.review.entries[0]
            .as_ref()
            .unwrap()
            .idx,
        idx
    );
    assert!(!egui::Popup::is_any_open(&view.ctx));
    assert_eq!(view.ctx.memory(|m| m.focused()), Some(selector));
}
