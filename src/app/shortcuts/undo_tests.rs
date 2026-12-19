use super::*;

/// egui itself marks a press of a key that is still down as a repeat.
fn ctrl_z_down() -> egui::Event {
    egui::Event::Key {
        key: egui::Key::Z,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::CTRL,
    }
}

fn ctrl_z_up() -> egui::Event {
    egui::Event::Key {
        key: egui::Key::Z,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: egui::Modifiers::CTRL,
    }
}

/// Runs one frame per entry of `frames` and reports, for each, whether undo
/// triggered and whether any of its events were left for another handler.
fn frames(frames: Vec<Vec<egui::Event>>) -> Vec<(bool, bool)> {
    let bindings = ShortcutBindings::default();
    let ctx = egui::Context::default();
    frames
        .into_iter()
        .map(|events| {
            let mut result = (false, false);
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    modifiers: egui::Modifiers::CTRL,
                    ..Default::default()
                },
                |ui| {
                    let triggered = bindings.consume_pressed(ShortcutAction::Undo, ui.ctx());
                    let left = bindings.is_triggered(ShortcutAction::Undo, ui.ctx());
                    result = (triggered, left);
                },
            );
            result
        })
        .collect()
}

#[test]
fn undo_triggers_once_per_press_and_consumes_held_key_repeats() {
    assert_eq!(
        frames(vec![
            vec![ctrl_z_down()],
            vec![ctrl_z_down(), ctrl_z_down()],
            vec![ctrl_z_up(), ctrl_z_down()],
        ]),
        [(true, false), (false, false), (true, false)]
    );
}
