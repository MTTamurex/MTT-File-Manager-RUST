use super::*;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Shape};

#[test]
fn undo_in_find_does_not_restore_the_base_name() {
    let ctx = egui::Context::default();
    let mut state = BatchRenameState::new(vec!["file.txt".into(), "other.txt".into()]);
    let frame = |state: &mut BatchRenameState, events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                render(ui, state, false, |_, name| name);
            },
        )
    };
    let focus = |state: &mut BatchRenameState, label: &str| {
        let _ = frame(state, vec![]);
        let output = frame(state, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + egui::vec2(2.0, 3.0))
                }
                _ => None,
            })
            .expect("visible text field");
        for pressed in [true, false] {
            let click = Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let _ = frame(state, vec![Event::PointerMoved(pos), click]);
        }
        let _ = frame(state, vec![]);
        ctx.memory(|memory| memory.focused())
            .expect("focused field")
    };
    let base = focus(&mut state, "file");
    ctx.memory_mut(|memory| memory.surrender_focus(base));
    state.method = RenameMethod::Replace;
    let find = focus(&mut state, &t!("batch_rename.find_hint"));
    let undo = Event::Key {
        key: Key::Z,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::CTRL | Modifiers::COMMAND,
    };
    let _ = frame(&mut state, vec![undo]);
    assert!(state.replace.find.is_empty());
    let replacement = focus(&mut state, &t!("batch_rename.replace_with_hint"));
    assert_ne!(base, find);
    assert_ne!(find, replacement);
    assert_ne!(base, replacement);
}
