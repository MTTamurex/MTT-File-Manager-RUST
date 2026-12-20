use super::*;

#[test]
fn closing_settings_releases_focus_before_the_next_file_shortcut() {
    for accessible in [false, true] {
        let ctx = context();
        let mut frame = sidebar_frames(&ctx);
        let (_, _, output) = frame(tab());
        let close = close_node(&output).0;
        let events = if accessible {
            frame(tab()); // Focus remains on General when a screen reader clicks Close.
            vec![accessible_click(close)]
        } else {
            vec![key(Key::Enter, true), key(Key::Enter, false)]
        };
        assert!(!frame(events).0);
        let input = RawInput {
            events: vec![key(Key::F2, true)],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            assert!(
                !ui.ctx().egui_wants_keyboard_input(),
                "accessible: {accessible}"
            );
            assert!(ui.input(|i| i.key_pressed(Key::F2)));
        });
    }
}

#[test]
fn navigation_after_close_cannot_restore_focus_to_a_dismissed_window() {
    for navigation in [shift_tab(), tab(), vec![key(Key::ArrowUp, true)]] {
        let ctx = context();
        let mut frame = sidebar_frames(&ctx);
        frame(tab());
        let mut events = vec![key(Key::Enter, true), key(Key::Enter, false)];
        events.extend(navigation.clone());
        assert!(!frame(events).0);
        let _ = ctx.run_ui(RawInput::default(), |ui| {
            assert!(!ui.ctx().egui_wants_keyboard_input(), "{navigation:?}");
        });
    }
}

#[test]
fn a_click_or_deferred_activation_does_not_leave_a_shift_tab_pending() {
    for pointer in [true, false] {
        let ctx = context();
        let mut frame = sidebar_frames(&ctx);
        frame(tab());
        let mut events = if pointer {
            let close = ctx.memory(|m| m.focused().unwrap());
            let pos = ctx.read_response(close).unwrap().interact_rect.center();
            frame(vec![Event::PointerMoved(pos), button(pos, true)]);
            vec![button(pos, false)]
        } else {
            frame(tab());
            let mut back = shift_tab();
            back.extend([key(Key::Enter, true), key(Key::Enter, false)]);
            assert!(frame(back).0);
            vec![]
        };
        events.extend(shift_tab());
        assert!(!frame(events).0, "pointer: {pointer}");
        let _ = ctx.run_ui(RawInput::default(), |ui| {
            assert!(!ui.ctx().egui_wants_keyboard_input(), "pointer: {pointer}");
        });
    }
}

#[test]
fn reopening_immediately_does_not_reactivate_close() {
    let ctx = context();
    let mut frame = sidebar_frames(&ctx);
    frame(tab());
    let press = || vec![key(Key::Enter, true), key(Key::Enter, false)];
    assert!(!frame(press()).0);
    let (open, section, output) = frame(press());
    assert!(open);
    assert!(!reported_close(&output));
    assert_eq!(section, SettingsSection::Appearance);
    frame(tab());
    assert!(!frame(press()).0);
}

#[test]
fn moving_accessibility_focus_and_activating_in_one_frame_respects_event_order() {
    for to_close in [true, false] {
        for move_first in [true, false] {
            let ctx = context();
            let mut frame = sidebar_frames(&ctx);
            let (_, _, output) = frame(tab());
            let close = close_node(&output).0;
            frame(tab());
            let general = ctx.memory(|m| m.focused().unwrap().accesskit_id());
            let target = if to_close {
                close
            } else {
                frame(vec![accessible_focus(close)]);
                general
            };
            let mut events = vec![accessible_focus(target), key(Key::Enter, true)];
            if !move_first {
                events.reverse();
            }
            let (open, section, output) = frame(events);
            let closes = to_close == move_first;
            assert_eq!(
                open, !closes,
                "to close: {to_close}, move first: {move_first}"
            );
            assert_eq!(reported_close(&output), closes);
            let expected = if closes {
                SettingsSection::Appearance
            } else {
                SettingsSection::General
            };
            assert_eq!(section, expected);
        }
    }
}

#[test]
fn accessible_focus_after_shift_tab_uses_the_new_keyboard_target() {
    let ctx = context();
    let mut frame = sidebar_frames(&ctx);
    let (_, _, output) = frame(tab());
    let close = close_node(&output).0;
    frame(shift_tab()); // Focus moves to the last switch at the start of the next pass.
    let (open, section, output) = frame(vec![key(Key::Space, true), accessible_focus(close)]);
    assert!(open);
    assert!(!reported_close(&output));
    assert!(sidebar::content_clicked(&output));
    assert_eq!(section, SettingsSection::Appearance);
    assert_eq!(ctx.memory(|m| m.focused().unwrap().accesskit_id()), close);
}

#[test]
fn closing_by_keyboard_ignores_a_later_accessible_click_on_a_section() {
    let ctx = context();
    let mut frame = sidebar_frames(&ctx);
    let (_, _, output) = frame(tab());
    let close = close_node(&output).0;
    frame(tab());
    let general = ctx.memory(|m| m.focused().unwrap().accesskit_id());
    frame(vec![accessible_focus(close)]);
    let (open, section, output) = frame(vec![key(Key::Enter, true), accessible_click(general)]);
    assert!(!open);
    assert!(reported_close(&output));
    assert_eq!(section, SettingsSection::Appearance);
}
