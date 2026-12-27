use crate::app::shortcuts::ShortcutEditorState;
use eframe::egui;

pub(super) fn primary_release(events: &[egui::Event]) -> Option<usize> {
    events.iter().position(|event| {
        matches!(
            event,
            egui::Event::PointerButton {
                button: egui::PointerButton::Primary,
                pressed: false,
                ..
            }
        )
    })
}

pub(super) fn dismissal_requested(
    ctx: &egui::Context,
    editor: &mut ShortcutEditorState,
    backdrop_clicked: bool,
) -> bool {
    if backdrop_clicked {
        // The backdrop is hit-tested while events are set aside for settings.
        // Its primary release marks the end of input for the dialog.
        ctx.input_mut(|input| {
            let end = primary_release(&input.events).unwrap_or(0);
            input.events.truncate(end);
        });
    }
    let dismiss = settings_escape_closes_window(ctx, editor) || backdrop_clicked;
    if dismiss {
        crate::ui::components::settings_ui::interaction::prepare_dismissal(ctx);
    }
    dismiss
}

pub(super) fn child_owns_input(ctx: &egui::Context) -> bool {
    egui::Popup::is_any_open(ctx)
        || ctx.memory(|memory| {
            memory
                .top_modal_layer()
                .is_some_and(|layer| layer != super::backdrop_layer())
        })
}

pub(super) fn settings_escape_closes_window(
    ctx: &egui::Context,
    editor: &mut ShortcutEditorState,
) -> bool {
    // Popups and creation dialogs own Escape while they are open. Settings
    // runs before those widgets, so leave the event for the topmost one.
    let capturing = editor.is_capturing();
    if !capturing && child_owns_input(ctx) {
        return false;
    }
    let pressed = ctx.input_mut(|input| {
        let mut pressed = false;
        input.events.retain(|event| {
            if let egui::Event::Key {
                key: egui::Key::Escape,
                pressed: true,
                repeat,
                ..
            } = event
            {
                pressed |= !repeat;
                return false;
            }
            // Settings is drawn once more on dismissal. Keep only edits
            // completed before Escape, unless it just canceled key capture.
            capturing || !pressed
        });
        pressed
    });
    if pressed && capturing {
        editor.clear();
        return false;
    }
    pressed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::components::settings_ui::toggle_switch;
    use egui::{accesskit, Event, Key, Modifiers};

    fn press(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn button(pos: egui::Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn accessible(id: egui::Id, action: accesskit::Action) -> Event {
        Event::AccessKitActionRequest(accesskit::ActionRequest {
            action,
            target_tree: accesskit::TreeId::ROOT,
            target_node: id.accesskit_id(),
            data: None,
        })
    }

    fn switch_frames() -> impl FnMut(Vec<Event>, bool) -> (bool, egui::Response, bool) {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut editor = ShortcutEditorState::default();
        let mut hidden = false;
        move |events, backdrop| {
            let mut result = None;
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                let closed = dismissal_requested(ui.ctx(), &mut editor, backdrop);
                let switch = toggle_switch(ui, &mut hidden, "Hide command bar");
                result = Some((closed, switch, hidden));
            });
            result.unwrap()
        }
    }

    #[test]
    fn escape_keeps_only_command_bar_edits_made_before_dismissal() {
        #[derive(Debug)]
        enum Activation {
            Keyboard(Key),
            Pointer,
            Accessible,
        }
        use Activation::*;

        for activation in [
            Pointer,
            Accessible,
            Keyboard(Key::Enter),
            Keyboard(Key::Space),
        ] {
            for escape_first in [false, true] {
                let mut frame = switch_frames();
                let (_, switch, _) = frame(vec![], false);
                let click = match activation {
                    Keyboard(key) => {
                        switch.request_focus();
                        press(key)
                    }
                    Pointer => {
                        let pos = switch.rect.center();
                        frame(vec![button(pos, true)], false);
                        button(pos, false)
                    }
                    Accessible => accessible(switch.id, accesskit::Action::Click),
                };
                let mut events = vec![click, press(Key::Escape)];
                if escape_first {
                    events.reverse();
                }
                let (closed, switch, hidden) = frame(events, false);
                assert!(closed);
                assert_eq!(hidden, !escape_first, "activation: {activation:?}");
                assert_eq!(switch.changed(), hidden);
            }
        }
    }

    #[test]
    fn tab_after_escape_does_not_focus_the_dismissed_switch() {
        let ctx = egui::Context::default();
        let mut editor = ShortcutEditorState::default();
        let input = egui::RawInput {
            events: vec![press(Key::Escape), press(Key::Tab), press(Key::Space)],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            assert!(dismissal_requested(ui.ctx(), &mut editor, false));
            let switch = toggle_switch(ui, &mut false, "Hide command bar");
            assert!(!switch.changed());
        });
        let _ = ctx.run_ui(Default::default(), |ui| {
            assert!(!ui.ctx().egui_wants_keyboard_input());
        });
    }

    #[test]
    fn escape_respects_the_order_of_accessibility_focus_and_activation() {
        for focus_index in 0..=2 {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut editor = ShortcutEditorState::default();
            let mut hidden = false;
            let mut recycle = false;
            let mut target = egui::Id::NULL;
            for closing in [false, true] {
                let mut input = egui::RawInput::default();
                if closing {
                    let focus = accessible(target, accesskit::Action::Focus);
                    input.events = vec![press(Key::Space), press(Key::Escape)];
                    input.events.insert(focus_index, focus);
                }
                let _ = ctx.run_ui(input, |ui| {
                    assert_eq!(dismissal_requested(ui.ctx(), &mut editor, false), closing);
                    target = toggle_switch(ui, &mut recycle, "Recycle Bin").id;
                    let bar = toggle_switch(ui, &mut hidden, "Hide command bar");
                    if !closing {
                        bar.request_focus();
                    }
                });
            }
            assert_eq!((hidden, recycle), (focus_index != 0, focus_index == 0));
            assert!(!ctx.egui_wants_keyboard_input());
        }
    }

    #[test]
    fn clicking_outside_settings_limits_switch_edits_to_before_the_release() {
        for backdrop_first in [false, true] {
            let mut frame = switch_frames();
            let pos = egui::pos2(250.0, 120.0);
            let (_, switch, _) = frame(vec![button(pos, true)], false);
            let activate = accessible(switch.id, accesskit::Action::Click);
            let mut events = vec![activate, button(pos, false)];
            if backdrop_first {
                events.reverse();
            }
            let (closed, switch, hidden) = frame(events, true);
            assert!(closed);
            assert_eq!(hidden, !backdrop_first);
            assert_eq!(switch.changed(), hidden);
        }
    }
}
