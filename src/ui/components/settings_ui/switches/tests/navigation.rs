use super::*;

fn previous(key: Key) -> Event {
    let mut event = key_event(key, true);
    if let Event::Key {
        key: Key::Tab,
        modifiers,
        ..
    } = &mut event
    {
        *modifiers = egui::Modifiers::SHIFT;
    }
    event
}

#[test]
fn shortcuts_with_enter_or_space_do_not_toggle_the_command_bar() {
    use egui::Modifiers;

    for (key, modifiers) in [
        (Key::Enter, Modifiers::ALT),
        (Key::Space, Modifiers::CTRL),
        (Key::Enter, Modifiers::COMMAND),
        (Key::Space, Modifiers::SHIFT),
    ] {
        let ctx = egui::Context::default();
        let mut hidden = false;
        let mut frame = |events| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                toggle_switch(ui, &mut hidden, "Hide command bar");
            });
            let clicked = output
                .platform_output
                .events
                .iter()
                .any(|event| matches!(event, egui::output::OutputEvent::Clicked(_)));
            (hidden, clicked)
        };
        frame(vec![key_event(Key::Tab, true), key_event(Key::Tab, false)]);
        let shortcut = Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        // The modifier can be up again by the time egui draws the switch.
        let result = frame(vec![shortcut, key_event(key, false)]);
        assert_eq!(result, (false, false), "{modifiers:?}+{key:?}");
        assert_eq!(frame(vec![key_event(key, true)]), (true, true));
    }
}

#[test]
fn reversing_navigation_keeps_the_command_bar_switch_in_order() {
    for (back, forward) in [(Key::Tab, Key::Tab), (Key::ArrowUp, Key::ArrowDown)] {
        for activate_first in [true, false] {
            let ctx = egui::Context::default();
            let mut recycle = false;
            let mut hidden = false;
            let mut next = vec![key_event(forward, true), key_event(Key::Enter, true)];
            if activate_first {
                next.reverse();
            }
            for events in [vec![], vec![previous(back), key_event(back, false)], next] {
                let initial = events.is_empty();
                let input = egui::RawInput {
                    events,
                    ..Default::default()
                };
                let _ = ctx.run_ui(input, |ui| {
                    ui.memory_mut(|m| m.set_modal_layer(ui.layer_id()));
                    toggle_switch(ui, &mut recycle, "Recycle Bin");
                    let switch = toggle_switch(ui, &mut hidden, "Hide command bar");
                    if initial {
                        switch.request_focus();
                    }
                    let following = ui.button("Next");
                    assert!(!following.clicked());
                    assert!(
                        switch.has_focus(),
                        "{forward:?}, activate first: {activate_first}"
                    );
                });
            }
            assert_eq!((recycle, hidden), (activate_first, !activate_first));
        }
    }
}

#[test]
fn activation_in_the_same_frame_as_backward_navigation_reaches_the_intended_switch() {
    for back in [Key::Tab, Key::ArrowUp, Key::ArrowLeft] {
        for key in [Key::Space, Key::Enter] {
            for activate_first in [true, false] {
                let ctx = egui::Context::default();
                let mut hidden = false;
                let mut minimize = false;
                let mut events = vec![previous(back), key_event(key, true)];
                if activate_first {
                    events.reverse();
                }
                let mut changes = [0, 0];
                let mut clicks = Vec::new();
                for (step, events) in [
                    vec![],
                    events,
                    vec![key_event(key, true)],
                    vec![key_event(key, false)],
                ]
                .into_iter()
                .enumerate()
                {
                    let mut input = egui::RawInput {
                        events,
                        ..Default::default()
                    };
                    filter_held_keys(&ctx, &mut input);
                    let output = ctx.run_ui(input, |ui| {
                        ui.memory_mut(|m| m.set_modal_layer(ui.layer_id()));
                        let bar = toggle_switch(ui, &mut hidden, "Hide command bar");
                        let next = toggle_switch(ui, &mut minimize, "Minimize");
                        if step == 0 {
                            next.request_focus();
                        } else if step >= 2 {
                            assert!(bar.has_focus());
                        }
                        changes[0] += usize::from(bar.changed());
                        changes[1] += usize::from(next.changed());
                    });
                    for event in output.platform_output.events {
                        if let egui::output::OutputEvent::Clicked(info) = event {
                            clicks.push(info.label.unwrap());
                        }
                    }
                }
                assert_eq!(
                    (hidden, minimize),
                    (!activate_first, activate_first),
                    "{back:?}, {key:?}, activate first: {activate_first}"
                );
                assert_eq!(changes, [usize::from(hidden), usize::from(minimize)]);
                let expected = if hidden {
                    "Hide command bar"
                } else {
                    "Minimize"
                };
                assert_eq!(clicks, [expected]);
            }
        }
    }
}

#[test]
fn a_released_key_after_shift_tab_cannot_activate_a_switch_after_focus_loss() {
    for lose_focus in [false, true] {
        let ctx = egui::Context::default();
        let mut hidden = false;
        let mut minimize = false;
        let keys = vec![
            previous(Key::Tab),
            key_event(Key::Space, true),
            Event::Text(" ".into()),
            key_event(Key::Space, false),
        ];
        for (step, events) in [vec![], keys, vec![], vec![]].into_iter().enumerate() {
            let input = egui::RawInput {
                focused: step != 2 || !lose_focus,
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                toggle_switch(ui, &mut hidden, "Hide command bar");
                let next = toggle_switch(ui, &mut minimize, "Minimize");
                if step == 0 {
                    next.request_focus();
                } else if step == 1 {
                    ui.input(|input| {
                        assert!(!input.key_pressed(Key::Space));
                        assert!(input.key_released(Key::Space));
                        assert!(!input.events.contains(&Event::Text(" ".into())));
                    });
                }
            });
        }
        assert!(!minimize);
        assert_eq!(hidden, !lose_focus);
    }
}
