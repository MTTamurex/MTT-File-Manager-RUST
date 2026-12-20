use super::*;
use crate::app::navigation_state::SettingsSection;
use crate::ui::components::{copy_progress_panel::filter_held_keys, settings_window};
use egui::Key;

mod controls;
mod dismissal;
mod sidebar;
use sidebar::sidebar_frames;

fn key(key: Key, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

fn accessible_focus(id: accesskit::NodeId) -> Event {
    Event::AccessKitActionRequest(accesskit::ActionRequest {
        action: accesskit::Action::Focus,
        target_tree: accesskit::TreeId::ROOT,
        target_node: id,
        data: None,
    })
}

#[test]
fn activation_in_the_same_frame_as_tab_respects_key_order() {
    for activation in [Key::Enter, Key::Space] {
        for tab_first in [false, true] {
            let ctx = context();
            let mut frame = header_frames(&ctx);
            let mut events = vec![key(Key::Tab, true), key(activation, true)];
            if !tab_first {
                events.reverse();
            }
            let (output, keep_open) = frame(320.0, events);
            assert_eq!(
                keep_open, !tab_first,
                "{activation:?}, tab first: {tab_first}"
            );
            assert_eq!(reported_close(&output), !keep_open);
        }
    }
}

#[test]
fn tabbing_away_from_close_keeps_enter_with_its_intended_button() {
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
        tab_away_from_close(modifiers, true);
        tab_away_from_close(modifiers, false);
    }
}

fn tab_away_from_close(modifiers: Modifiers, tab_first: bool) {
    let ctx = context();
    let mut icons = SvgIconManager::new();
    let mut frame = |events| {
        let mut keep_open = true;
        let mut next_clicked = false;
        let input = RawInput {
            events,
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            render_settings_title_bar(ui, &mut icons, true, &mut keep_open);
            next_clicked = ui.button("Next").clicked();
        });
        (keep_open, next_clicked)
    };
    assert_eq!(frame(vec![key(Key::Tab, true)]), (true, false));
    let close = ctx.memory(|memory| memory.focused()).unwrap();
    frame(vec![key(Key::Tab, false)]);
    let tab = Event::Key {
        key: Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    let mut events = vec![tab, key(Key::Enter, true)];
    if !tab_first {
        events.reverse();
    }
    let (keep_open, next_clicked) = frame(events);
    assert_eq!(
        keep_open, tab_first,
        "{modifiers:?}, Tab first: {tab_first}"
    );
    if keep_open {
        if modifiers.is_none() {
            assert!(next_clicked, "Enter after Tab belongs to the next button");
        }
        frame(vec![]);
        assert_ne!(ctx.memory(|memory| memory.focused()), Some(close));
    } else {
        assert!(!next_clicked, "the close key also activated another button");
    }
}

#[test]
fn tabbing_to_close_while_holding_a_key_requires_a_fresh_press() {
    for activation in [Key::Enter, Key::Space] {
        let ctx = context();
        let mut frame = header_frames(&ctx);
        let mut stays_open = |events| frame(320.0, events).1;
        assert!(stays_open(vec![key(activation, true)]));
        assert!(stays_open(vec![key(Key::Tab, true), key(activation, true)]));
        assert!(stays_open(vec![
            key(Key::Tab, false),
            key(activation, false)
        ]));
        assert!(!stays_open(vec![key(activation, true)]));
    }
}

#[test]
fn activation_before_tab_does_not_click_or_type_in_the_next_control() {
    for (activation, held) in [
        (Key::Enter, false),
        (Key::Space, false),
        (Key::Enter, true),
        (Key::Space, true),
    ] {
        let ctx = context();
        let mut icons = SvgIconManager::new();
        let mut text = String::new();
        let mut keep_open = true;
        let mut focus = vec![key(Key::Tab, true), key(Key::Tab, false)];
        if held {
            focus.insert(0, key(activation, true));
        }
        let mut events = vec![key(activation, true)];
        if activation == Key::Space {
            events.push(Event::Text(" ".into()));
        } else {
            events.push(key(activation, true)); // Auto-repeat in the same frame.
        }
        events.push(key(Key::Tab, true));
        for events in [focus, events] {
            let input = RawInput {
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                render_settings_title_bar(ui, &mut icons, true, &mut keep_open);
                if activation == Key::Space {
                    ui.text_edit_singleline(&mut text);
                } else {
                    assert!(!ui.button("Next").clicked());
                }
            });
        }
        assert_eq!(keep_open, held);
        assert!(text.is_empty());
    }
}

#[test]
fn holding_the_close_key_does_not_reach_the_file_view_until_released() {
    use crate::app::operations::navigation::keyboard::process_list_keyboard_input;

    for activation in [Key::Enter, Key::Space] {
        let ctx = context();
        let mut frame = header_frames(&ctx);
        let press = || {
            let mut events = vec![key(activation, true)];
            if activation == Key::Space {
                events.push(Event::Text(" ".into()));
            }
            events
        };
        frame(320.0, vec![key(Key::Tab, true), key(Key::Tab, false)]);
        assert!(!frame(320.0, press()).1);
        let _ = ctx.run_ui(RawInput::default(), |_| {});

        for released in [false, true] {
            let mut input = RawInput::default();
            if released {
                input.events.push(key(activation, false));
            }
            input.events.extend(press());
            filter_held_keys(&ctx, &mut input);
            let _ = ctx.run_ui(input, |ui| {
                let nav = process_list_keyboard_input(ui, Some(0), 2, 24., 480., None);
                assert_eq!(nav.enter_pressed, released && activation == Key::Enter);
                if activation == Key::Space {
                    ui.input(|input| {
                        assert_eq!(input.key_pressed(Key::Space), released);
                        assert_eq!(input.events.contains(&Event::Text(" ".into())), released);
                    });
                }
            });
        }
    }
}

#[test]
fn clicking_just_outside_close_releases_keyboard_focus() {
    let ctx = context();
    let mut frame = header_frames(&ctx);
    frame(320.0, tab());
    assert!(ctx.memory(|m| m.focused().is_some()));
    let pos = ctx.interactive_rects_last_pass()[0].left_center() - vec2(1.0, 0.0);
    let events = vec![
        Event::PointerMoved(pos),
        button(pos, true),
        button(pos, false),
    ];
    assert!(frame(320.0, events).1);
    assert!(ctx.memory(|m| m.focused().is_none()));
    assert!(frame(320.0, vec![key(Key::Enter, true)]).1);
}

#[test]
fn clipping_the_button_cancels_focus_and_blocks_accessible_clicks() {
    let ctx = context();
    ctx.enable_accesskit();
    let mut icons = SvgIconManager::new();
    let mut frame = |clipped, events| {
        let mut keep_open = true;
        let input = RawInput {
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            ui.set_width(320.0);
            if clipped {
                ui.shrink_clip_rect(Rect::from_min_size(ui.max_rect().min, vec2(200.0, 48.0)));
            }
            render_settings_title_bar(ui, &mut icons, true, &mut keep_open);
        });
        (output, keep_open)
    };
    let (visible, _) = frame(false, vec![key(Key::Tab, true)]);
    let id = close_node(&visible).0;
    assert!(ctx.memory(|m| m.focused().is_some()));
    assert!(frame(true, vec![key(Key::Enter, true)]).1);
    assert!(ctx.memory(|m| m.focused().is_none()));
    let (clipped, keep_open) = frame(true, vec![accessible_click(id)]);
    assert!(keep_open);
    assert!(close_node(&clipped).1.is_disabled());
    frame(false, vec![]);
    let pos = ctx.interactive_rects_last_pass()[0].center();
    frame(false, vec![button(pos, true)]);
    frame(true, vec![]);
    let (restored, keep_open) = frame(false, vec![button(pos, false)]);
    assert!(keep_open, "hiding the X must cancel the pending click");
    assert!(!reported_close(&restored));
    assert!(!frame(false, vec![accessible_click(id)]).1);
}

fn tab() -> Vec<Event> {
    vec![key(Key::Tab, true), key(Key::Tab, false)]
}

fn shift_tab() -> Vec<Event> {
    let mut back = tab();
    if let Event::Key { modifiers, .. } = &mut back[0] {
        *modifiers = Modifiers::SHIFT;
    }
    back
}

#[test]
fn enter_before_tab_uses_the_focus_restored_by_shift_tab() {
    for returning_to_close in [false, true] {
        let ctx = context();
        let mut frame = sidebar_frames(&ctx);
        let (_, _, output) = frame(tab());
        let close = close_node(&output).0;
        assert_eq!(ctx.memory(|m| m.focused().unwrap()).accesskit_id(), close);
        if returning_to_close {
            frame(tab()); // General
        }
        frame(shift_tab());
        let (open, section, output) = frame(vec![key(Key::Enter, true), key(Key::Tab, true)]);
        assert_eq!(open, !returning_to_close);
        assert_eq!(section, SettingsSection::Appearance);
        assert_eq!(reported_close(&output), !open);
        assert_eq!(sidebar::content_clicked(&output), open);
    }
}

#[test]
fn tab_after_shift_tab_moves_past_close_before_the_next_key() {
    for activation in [Key::Enter, Key::Space] {
        let ctx = context();
        let mut frame = sidebar_frames(&ctx);
        frame(tab()); // Close
        frame(tab()); // General
        let general = ctx.memory(|m| m.focused().unwrap());
        frame(shift_tab());
        let mut next = tab();
        next.push(key(activation, true));
        let (open, section, output) = frame(next);
        assert!(open);
        assert_eq!(ctx.memory(|m| m.focused()), Some(general));
        assert_eq!(section, SettingsSection::General);
        assert!(!reported_close(&output));
    }
}

#[test]
fn reversing_shift_tab_while_holding_a_key_does_not_repeat_the_sidebar_action() {
    for activation in [Key::Enter, Key::Space] {
        let ctx = context();
        let mut frame = sidebar_frames(&ctx);
        frame(tab()); // Close
        frame(tab()); // General
        let clicked = |output: &egui::FullOutput| {
            output
                .platform_output
                .events
                .iter()
                .any(|event| matches!(event, egui::output::OutputEvent::Clicked(_)))
        };
        assert!(clicked(&frame(vec![key(activation, true)]).2));
        frame(shift_tab());
        let mut next = tab();
        next.push(key(activation, true));
        for events in [next, vec![key(activation, true)]] {
            let (open, section, output) = frame(events);
            assert!(open);
            assert!(!clicked(&output));
            assert_eq!(section, SettingsSection::General);
        }
        let fresh = vec![key(activation, false), key(activation, true)];
        assert!(clicked(&frame(fresh).2));
    }
}

#[test]
fn holding_a_key_while_tabbing_through_close_does_not_select_a_section() {
    for activation in [Key::Enter, Key::Space] {
        let ctx = context();
        let mut frame = sidebar_frames(&ctx);
        frame(vec![key(activation, true)]);
        assert!(frame(tab()).0);
        let mut next = tab();
        next.push(key(activation, true));
        for events in [next, vec![key(activation, true)]] {
            let (open, section, _) = frame(events);
            assert!(open);
            assert_eq!(section, SettingsSection::Appearance);
        }
        let (open, section, _) = frame(vec![key(activation, false), key(activation, true)]);
        assert!(open);
        assert_eq!(section, SettingsSection::General);
    }
}

#[test]
fn accessible_close_does_not_also_activate_the_focused_section() {
    let ctx = context();
    let mut frame = sidebar_frames(&ctx);
    let (_, _, output) = frame(tab());
    let close = close_node(&output).0;
    frame(tab()); // General
    let (open, section, _) = frame(vec![accessible_click(close), key(Key::Enter, true)]);
    assert!(!open);
    assert_eq!(section, SettingsSection::Appearance);
}
