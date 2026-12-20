use super::*;
use crate::app::shortcuts::{ShortcutAction, ShortcutBindings, ShortcutEditorState};
use crate::ui::components::{settings_ui, shortcut_settings};

fn frame(
    ctx: &egui::Context,
    events: Vec<Event>,
    mut body: impl FnMut(&mut egui::Ui),
) -> (bool, egui::FullOutput) {
    let mut icons = SvgIconManager::new();
    let mut open = true;
    let mut input = RawInput {
        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0))),
        events,
        ..Default::default()
    };
    filter_held_keys(ctx, &mut input);
    let output = ctx.run_ui(input, |ui| {
        let pending = settings_window::disable_background(ui);
        assert!(!settings_window::render_settings_backdrop(ctx));
        pending.restore(ctx);
        open &= !settings_window::keyboard::dismissal_requested(
            ctx,
            &mut ShortcutEditorState::default(),
            false,
        );
        settings_window::geometry::window(ctx, None).show(ctx, |ui| {
            render_settings_title_bar(ui, &mut icons, true, &mut open);
            settings_window::show_body(ui, open, &mut body);
        });
        if !open {
            settings_window::finish_input(ctx);
        }
    });
    (open, output)
}

#[test]
fn a_field_keeps_edits_before_close_and_ignores_later_input() {
    #[derive(Debug)]
    enum Action {
        Pointer,
        AccessibleClick,
        FocusAndEnter,
    }
    for action in [
        Action::Pointer,
        Action::AccessibleClick,
        Action::FocusAndEnter,
    ] {
        let ctx = context();
        ctx.enable_accesskit();
        let mut text = String::new();
        let mut field = |ui: &mut egui::Ui| settings_ui::text_edit(ui, 200.0, &mut text);
        frame(&ctx, vec![], |ui| {
            field(ui);
        });
        let (_, output) = frame(&ctx, vec![], |ui| field(ui).request_focus());
        let (close, node) = close_node(&output);
        let mut events = vec![
            Event::Text("a".into()),
            key(Key::Space, true),
            Event::Text(" ".into()),
            key(Key::Space, false),
            Event::Text("b".into()),
        ];
        match action {
            Action::AccessibleClick => events.push(accessible_click(*close)),
            Action::FocusAndEnter => {
                events.extend([
                    accessible_focus(*close),
                    Event::Text("x".into()),
                    key(Key::Enter, true),
                ]);
            }
            Action::Pointer => {
                let bounds = node.bounds().unwrap();
                let pos = pos2(bounds.x0 as f32 + 10.0, bounds.y0 as f32 + 10.0);
                events.extend([
                    Event::PointerMoved(pos),
                    button(pos, true),
                    button(pos, false),
                ]);
            }
        }
        events.extend([Event::Text("c".into()), Event::Paste("d".into())]);
        let (open, output) = frame(&ctx, events, |ui| {
            field(ui);
        });
        assert!(!open);
        assert!(reported_close(&output));
        assert_eq!(text, "a b", "{action:?}");
        assert!(!ctx.egui_wants_keyboard_input());
    }
}

#[test]
fn shortcut_capture_accepts_only_keys_before_the_first_close_action() {
    for (capture_first, keyboard) in [(false, false), (true, false), (false, true)] {
        let ctx = context();
        ctx.enable_accesskit();
        let mut bindings = ShortcutBindings::default();
        let mut editor = ShortcutEditorState::default();
        let mut render = |ui: &mut egui::Ui| {
            shortcut_settings::render_shortcut_settings_section(ui, &mut bindings, &mut editor);
        };
        frame(&ctx, vec![], &mut render);
        let (_, output) = frame(&ctx, vec![], &mut render);
        let close = close_node(&output).0;
        let mut events = vec![accessible_click(close), key(Key::Backspace, true)];
        if capture_first || keyboard {
            events.reverse();
        }
        if keyboard {
            frame(&ctx, vec![accessible_focus(close)], &mut render);
            events.insert(0, key(Key::Enter, true));
        }
        editor.begin_capture(ShortcutAction::GoBack);
        let (open, _) = frame(&ctx, events, |ui| {
            shortcut_settings::render_shortcut_settings_section(ui, &mut bindings, &mut editor);
        });
        assert!(!open);
        assert_eq!(bindings.any_customized(), capture_first);
    }
}

#[test]
fn closing_settings_keeps_only_earlier_switch_edits() {
    for keyboard in [true, false] {
        for close_first in [false, true] {
            let ctx = context();
            ctx.enable_accesskit();
            let mut value = false;
            let mut switch =
                |ui: &mut egui::Ui| settings_ui::toggle_switch(ui, &mut value, "Setting");
            frame(&ctx, vec![], |ui| {
                switch(ui);
            });
            let (_, output) = frame(&ctx, vec![], |ui| switch(ui).request_focus());
            let id = ctx.memory(|m| m.focused().unwrap());
            let activate = if keyboard {
                key(Key::Space, true)
            } else {
                accessible_click(id.accesskit_id())
            };
            let mut events = vec![activate, accessible_click(close_node(&output).0)];
            if close_first {
                events.reverse();
            }
            let (open, output) = frame(&ctx, events, |ui| {
                switch(ui);
            });
            assert!(!open);
            assert!(reported_close(&output));
            assert_eq!(value, !close_first, "keyboard: {keyboard}");
            assert!(!ctx.egui_wants_keyboard_input());
        }
    }
}

#[test]
fn a_pointer_release_on_a_standard_button_only_counts_before_close() {
    for close_first in [false, true] {
        let ctx = context();
        ctx.enable_accesskit();
        let draw = |events| {
            let mut button = None;
            let (open, output) = frame(&ctx, events, |ui| {
                button = Some(ui.button("Apply"));
            });
            (open, output, button.unwrap())
        };
        draw(vec![]);
        let (_, output, apply) = draw(vec![]);
        let close = close_node(&output).0;
        let pos = apply.rect.center();
        draw(vec![Event::PointerMoved(pos), button(pos, true)]);
        let mut events = vec![button(pos, false), accessible_click(close)];
        if close_first {
            events.reverse();
        }
        let (open, _, apply) = draw(events);
        assert!(!open);
        assert_eq!(apply.clicked(), !close_first);
    }
}

#[test]
fn dismissal_keeps_the_switch_edit_and_ignores_a_later_button_release() {
    for escape in [true, false] {
        let ctx = context();
        ctx.enable_accesskit();
        let mut hidden = false;
        let mut draw = |events| {
            let mut apply = None;
            let (open, output) = frame(&ctx, events, |ui| {
                let bar = settings_ui::toggle_switch(ui, &mut hidden, "Hide command bar");
                if ui.input(|input| input.pointer.primary_pressed()) {
                    bar.request_focus();
                }
                apply = Some(ui.button("Apply"));
            });
            (open, output, apply.unwrap())
        };
        draw(vec![]);
        let (_, output, apply) = draw(vec![]);
        let pos = apply.rect.center();
        draw(vec![Event::PointerMoved(pos), button(pos, true)]);
        let dismiss = if escape {
            key(Key::Escape, true)
        } else {
            accessible_click(close_node(&output).0)
        };
        let (open, _, apply) = draw(vec![key(Key::Space, true), dismiss, button(pos, false)]);
        assert!(!open);
        assert!(hidden, "earlier switch edit lost, escape: {escape}");
        assert!(!apply.clicked(), "late click accepted, escape: {escape}");
        assert_eq!(ctx.pointer_latest_pos(), Some(pos));
    }
}

#[test]
fn closing_settings_dismisses_the_combo_and_keeps_only_earlier_choices() {
    let ctx = context();
    ctx.enable_accesskit();
    let mut combo = egui::Id::NULL;
    let mut item = egui::Id::NULL;
    let mut selected = false;
    let mut draw = |events, focus_item| {
        let (open, output) = frame(&ctx, events, |ui| {
            combo = egui::ComboBox::from_id_salt("location")
                .selected_text("Current")
                .show_ui(ui, |ui| {
                    let _ = ui.selectable_label(true, "Current");
                    let row = ui.selectable_label(false, "Other");
                    item = row.id;
                    if focus_item {
                        row.request_focus();
                    }
                    selected |= row.clicked();
                })
                .response
                .id;
        });
        (open, output, combo, item, selected)
    };
    draw(vec![], false);
    let (_, output, combo, _, _) = draw(vec![], false);
    let close = close_node(&output).0;
    for (navigating, choose_first) in [(false, false), (true, false), (false, true)] {
        draw(vec![accessible_click(combo.accesskit_id())], false);
        let (_, _, _, item, _) = draw(vec![], true);
        assert!(egui::ComboBox::is_open(&ctx, combo));
        assert!(ctx.memory(|m| m.has_focus(item)));
        if navigating {
            draw(shift_tab(), false); // Previous row gains focus on the closing pass.
        }
        let mut events = vec![
            accessible_click(close),
            accessible_click(item.accesskit_id()),
        ];
        if choose_first {
            events.reverse();
        }
        let (open, output, _, _, selected) = draw(events, false);
        assert!(!open);
        assert!(reported_close(&output));
        assert_eq!(selected, choose_first);
        assert!(!egui::Popup::is_any_open(&ctx));
        assert!(!ctx.egui_wants_keyboard_input(), "navigating: {navigating}");
        assert!(draw(vec![], false).0);
        assert!(!egui::ComboBox::is_open(&ctx, combo));
    }
}
