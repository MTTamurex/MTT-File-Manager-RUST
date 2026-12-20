use super::*;

fn render_frame(
    ctx: &egui::Context,
    shortcuts: &mut ShortcutBindings,
    editor: &mut ShortcutEditorState,
) -> egui::FullOutput {
    let (changed, output) = editor_frame(ctx, shortcuts, editor, vec![]);
    assert!(!changed);
    output
}

fn editor_frame(
    ctx: &egui::Context,
    shortcuts: &mut ShortcutBindings,
    editor: &mut ShortcutEditorState,
    events: Vec<egui::Event>,
) -> (bool, egui::FullOutput) {
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 2600.0),
        )),
        events,
        ..Default::default()
    };
    crate::ui::components::copy_progress_panel::filter_held_keys(ctx, &mut input);
    let mut changed = false;
    let output = ctx.run_ui(input, |ui| {
        ui.set_width(900.0);
        changed |= render_shortcut_settings_section(ui, shortcuts, editor);
    });
    (changed, output)
}

fn key(key: egui::Key, modifiers: egui::Modifiers, pressed: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}

fn reset_positions(output: &egui::FullOutput) -> Vec<f32> {
    let label = t!("settings.shortcuts_reset");
    output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::epaint::Shape::Text(text) if text.galley.text() == label => Some(text.pos.x),
            _ => None,
        })
        .collect()
}

#[test]
fn capturing_and_resetting_the_command_bar_shortcut_updates_the_palette() {
    use crate::app::command_palette::{catalog::Command, search::Results};

    let action = ShortcutAction::ToggleCommandBar;
    let mut shortcuts = ShortcutBindings::default();
    let mut editor = ShortcutEditorState::default();
    let mut results = Results::default();
    let mut check_palette = |bindings: &ShortcutBindings, expected: &str| {
        assert!(results.update(&action_label(action), bindings));
        let entry = results.entries.first().unwrap();
        assert_eq!(entry.command, Command::ToggleCommandBar);
        assert_eq!(entry.inputs, expected);
    };
    check_palette(&shortcuts, "Ctrl+Shift+B");

    editor.begin_capture(action);
    let modifiers = egui::Modifiers::CTRL | egui::Modifiers::SHIFT;
    let (changed, _) = editor_frame(
        &egui::Context::default(),
        &mut shortcuts,
        &mut editor,
        vec![key(egui::Key::K, modifiers, true)],
    );
    assert!(changed);
    assert!(!editor.is_capturing());
    check_palette(&shortcuts, "Ctrl+Shift+K");
    shortcuts.reset(action).unwrap();
    check_palette(&shortcuts, "Ctrl+Shift+B");
}

#[test]
fn recording_activation_and_tab_keys_keeps_focus_on_the_command_bar_button() {
    use crate::app::shortcuts::ShortcutBinding;
    use egui::{accesskit, Event, Key, Modifiers};
    let action = ShortcutAction::ToggleCommandBar;
    for (trigger, modifiers) in [
        (Key::Enter, Modifiers::CTRL),
        (Key::Space, Modifiers::CTRL),
        (Key::Tab, Modifiers::SHIFT),
    ] {
        let binding = ShortcutBinding::from_modifiers(trigger, modifiers);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut shortcuts = ShortcutBindings::default();
        let mut editor = ShortcutEditorState::default();
        let output = render_frame(&ctx, &mut shortcuts, &mut editor);
        let tree = output.platform_output.accesskit_update.unwrap();
        let (button, _) = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == accesskit::Role::Button && node.label() == Some("Ctrl+Shift+B")
            })
            .unwrap();
        let focus = Event::AccessKitActionRequest(accesskit::ActionRequest {
            action: accesskit::Action::Focus,
            target_tree: accesskit::TreeId::ROOT,
            target_node: *button,
            data: None,
        });
        let start = vec![
            focus,
            key(Key::Enter, Modifiers::NONE, true),
            key(Key::Enter, Modifiers::NONE, false),
        ];
        editor_frame(&ctx, &mut shortcuts, &mut editor, start);
        assert_eq!(editor.capturing_action, Some(action));
        let focused = ctx.memory(|memory| memory.focused()).unwrap();
        for fresh in [true, false] {
            let events = vec![key(trigger, modifiers, true)];
            let (changed, _) = editor_frame(&ctx, &mut shortcuts, &mut editor, events);
            assert_eq!(changed, fresh);
            assert_eq!(shortcuts.get(action), binding);
            assert!(!editor.is_capturing(), "{trigger:?}, fresh={fresh}");
            assert_eq!(ctx.memory(|memory| memory.focused()), Some(focused));
        }
    }
}

#[test]
fn capture_hint_and_validation_errors_do_not_move_reset_buttons() {
    let ctx = egui::Context::default();
    let mut shortcuts = ShortcutBindings::default();
    let mut editor = ShortcutEditorState::default();
    // Let the layout settle before comparing frames.
    for _ in 0..3 {
        render_frame(&ctx, &mut shortcuts, &mut editor);
    }
    let baseline = reset_positions(&render_frame(&ctx, &mut shortcuts, &mut editor));
    assert_eq!(baseline.len(), ShortcutAction::CONFIGURABLE_COUNT);

    editor.begin_capture(ShortcutAction::GoBack);
    for error in [
        None,
        Some(ShortcutValidationError::Unsupported),
        Some(ShortcutValidationError::Conflict(
            ShortcutAction::PreviousViewMode,
        )),
    ] {
        editor.message = error;
        for _ in 0..3 {
            render_frame(&ctx, &mut shortcuts, &mut editor);
        }
        let output = render_frame(&ctx, &mut shortcuts, &mut editor);
        let positions = reset_positions(&output);
        assert_eq!(positions.len(), baseline.len());
        for (before, after) in baseline.iter().zip(positions) {
            assert!(
                (before - after).abs() < 1.0,
                "reset moved from {before} to {after}"
            );
        }
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::epaint::Shape::Text(text) if text.galley.text() == t!("settings.shortcuts_press_binding_hint")
        )));
    }
}
