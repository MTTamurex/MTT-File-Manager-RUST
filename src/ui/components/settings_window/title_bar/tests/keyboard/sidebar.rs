use super::*;
use crate::ui::components::settings_ui::toggle_switch;

const CONTENT_LABEL: &str = "Setting";

fn show_window(
    ui: &mut egui::Ui,
    icons: &mut SvgIconManager,
    section: &mut SettingsSection,
    keep_open: &mut bool,
) {
    settings_window::geometry::window(ui.ctx(), None).show(ui.ctx(), |ui| {
        render_settings_title_bar(ui, icons, true, keep_open);
        settings_window::show_body(ui, *keep_open, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(settings_window::SIDEBAR_WIDTH);
                    settings_window::render_settings_sidebar(ui, section);
                });
                // Shift+Tab from Close wraps to the content, past the sidebar.
                ui.vertical(|ui| {
                    ui.add_space(16.0);
                    toggle_switch(ui, &mut false, CONTENT_LABEL);
                });
            });
        });
    });
}

pub(super) fn content_clicked(output: &egui::FullOutput) -> bool {
    output.platform_output.events.iter().any(|event| {
        matches!(event, egui::output::OutputEvent::Clicked(info)
            if info.label.as_deref() == Some(CONTENT_LABEL))
    })
}

pub(super) fn sidebar_frames(
    ctx: &egui::Context,
) -> impl FnMut(Vec<Event>) -> (bool, SettingsSection, egui::FullOutput) + '_ {
    ctx.enable_accesskit();
    let mut icons = SvgIconManager::new();
    let mut section = SettingsSection::Appearance;
    let mut frame = move |events| {
        let mut keep_open = true;
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0))),
            events,
            ..Default::default()
        };
        filter_held_keys(ctx, &mut input);
        let output = ctx.run_ui(input, |ui| {
            let pending = settings_window::disable_background(ui);
            assert!(!settings_window::render_settings_backdrop(ui.ctx()));
            pending.restore(ui.ctx());
            show_window(ui, &mut icons, &mut section, &mut keep_open);
            if !keep_open {
                settings_window::finish_input(ui.ctx());
            }
        });
        (keep_open, section, output)
    };
    frame(vec![]);
    frame(vec![]);
    frame
}

#[test]
fn arrow_and_activation_in_one_frame_respect_key_order() {
    for arrow in [Key::ArrowDown, Key::ArrowRight] {
        for activation in [Key::Enter, Key::Space] {
            for arrow_first in [true, false] {
                let ctx = context();
                let mut frame = sidebar_frames(&ctx);
                frame(tab());
                let mut events = vec![key(arrow, true), key(activation, true)];
                if !arrow_first {
                    events.reverse();
                }
                let (open, section, output) = frame(events);
                assert_eq!(open, arrow_first, "{arrow:?}, {activation:?}");
                assert_eq!(reported_close(&output), !open);
                let expected = if arrow_first {
                    SettingsSection::General
                } else {
                    SettingsSection::Appearance
                };
                assert_eq!(section, expected);
            }
        }
    }
}

#[test]
fn up_from_the_first_section_returns_to_close() {
    let ctx = context();
    let mut frame = sidebar_frames(&ctx);
    let (_, _, output) = frame(tab());
    let close = close_node(&output).0;
    frame(vec![key(Key::ArrowDown, true), key(Key::ArrowDown, false)]);
    let general = ctx
        .read_response(ctx.memory(|m| m.focused().unwrap()))
        .unwrap();
    assert_eq!(general.rect.width(), settings_window::SIDEBAR_WIDTH);
    frame(vec![key(Key::ArrowUp, true), key(Key::ArrowUp, false)]);
    frame(vec![]);
    assert_eq!(ctx.memory(|m| m.focused().unwrap()).accesskit_id(), close);
    let (open, section, output) = frame(vec![key(Key::Enter, true)]);
    assert!(!open);
    assert!(reported_close(&output));
    assert_eq!(section, SettingsSection::Appearance);
}

#[test]
fn right_from_the_sidebar_still_enters_the_content_pane() {
    let ctx = context();
    let mut frame = sidebar_frames(&ctx);
    frame(tab()); // Close
    frame(vec![key(Key::ArrowDown, true), key(Key::ArrowDown, false)]);
    frame(vec![
        key(Key::ArrowRight, true),
        key(Key::ArrowRight, false),
    ]);
    let (open, section, output) = frame(vec![key(Key::Enter, true)]);
    assert!(open);
    assert!(content_clicked(&output));
    assert_eq!(section, SettingsSection::Appearance);
}

#[test]
fn activation_while_returning_to_close_reaches_only_the_intended_button() {
    for back in [shift_tab(), vec![key(Key::ArrowUp, true)]] {
        for activation in [Key::Enter, Key::Space] {
            for back_first in [true, false] {
                let ctx = context();
                let mut frame = sidebar_frames(&ctx);
                frame(tab()); // Close
                frame(tab()); // General
                let mut events = back.clone();
                let index = if back_first { events.len() } else { 0 };
                events.insert(index, key(activation, true));
                if activation == Key::Space {
                    events.insert(index + 1, Event::Text(" ".into()));
                }
                let mut closes = 0;
                let mut clicks = 0;
                for events in [
                    events,
                    vec![key(activation, true)],
                    vec![key(activation, false)],
                ] {
                    let (open, section, output) = frame(events);
                    assert_eq!(reported_close(&output), !open);
                    closes += usize::from(!open);
                    clicks += output
                        .platform_output
                        .events
                        .iter()
                        .filter(|event| matches!(event, egui::output::OutputEvent::Clicked(_)))
                        .count();
                    let expected = if back_first {
                        SettingsSection::Appearance
                    } else {
                        SettingsSection::General
                    };
                    assert_eq!(section, expected, "{back:?}, {activation:?}");
                }
                assert_eq!(closes, usize::from(back_first), "{back:?}, {activation:?}");
                assert_eq!(clicks, 1);
            }
        }
    }
}

#[test]
fn reversing_shift_tab_from_close_wraps_back_to_close() {
    for quick in [false, true] {
        let ctx = context();
        let mut frame = sidebar_frames(&ctx);
        frame(tab());
        let close = ctx.memory(|m| m.focused().unwrap());
        frame(shift_tab());
        if !quick {
            frame(vec![]);
        }
        frame(tab());
        frame(vec![]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(close), "quick: {quick}");
        let (open, section, output) = frame(vec![key(Key::Enter, true)]);
        assert!(!open);
        assert!(reported_close(&output));
        assert_eq!(section, SettingsSection::Appearance);
    }
}

#[test]
fn activation_after_leaving_the_last_control_reaches_close_once() {
    for (forward, activation) in [
        (Key::Tab, Key::Enter),
        (Key::Tab, Key::Space),
        (Key::ArrowDown, Key::Enter),
        (Key::ArrowRight, Key::Space),
    ] {
        let ctx = context();
        let mut frame = sidebar_frames(&ctx);
        frame(tab());
        frame(shift_tab());
        frame(vec![]); // Last content control
        let mut events = vec![
            key(forward, true),
            key(forward, false),
            key(activation, true),
        ];
        if activation == Key::Space {
            events.push(Event::Text(" ".into()));
        }
        let mut closes = 0;
        for events in [events, vec![key(activation, false)], vec![]] {
            let (open, section, output) = frame(events);
            assert!(!content_clicked(&output));
            assert_eq!(section, SettingsSection::Appearance);
            assert_eq!(reported_close(&output), !open);
            closes += usize::from(!open);
        }
        assert_eq!(closes, 1, "{forward:?}, {activation:?}");
    }
}

#[test]
fn an_accessibility_focus_request_does_not_replay_a_sidebar_activation() {
    let ctx = context();
    let mut frame = sidebar_frames(&ctx);
    let (_, _, output) = frame(tab());
    let close = close_node(&output).0;
    frame(tab()); // General
    let mut next = tab();
    next.extend([key(Key::Enter, true), key(Key::Enter, false)]);
    assert_eq!(frame(next).1, SettingsSection::FileBrowsing);
    let (open, section, output) = frame(vec![accessible_focus(close)]);
    assert_eq!(ctx.memory(|m| m.focused().unwrap()).accesskit_id(), close);
    assert!(open);
    assert_eq!(section, SettingsSection::FileBrowsing);
    assert!(!reported_close(&output));
    assert!(!frame(vec![key(Key::Enter, true)]).0);
}

#[test]
fn submitting_a_text_field_after_moving_the_caret_does_not_activate_close() {
    let ctx = context();
    let mut icons = SvgIconManager::new();
    let mut text = String::from("Example");
    let mut keep_open = true;
    for step in 0..4 {
        let mut input = RawInput::default();
        if step == 2 {
            input.events = vec![key(Key::ArrowRight, true), key(Key::Enter, true)];
        }
        let output = ctx.run_ui(input, |ui| {
            ui.memory_mut(|m| m.set_modal_layer(ui.layer_id()));
            render_settings_title_bar(ui, &mut icons, true, &mut keep_open);
            settings_window::body_scroll::show(ui, |ui| {
                let field = ui.text_edit_singleline(&mut text);
                if step == 0 {
                    field.request_focus();
                } else if step == 2 {
                    assert!(field.lost_focus());
                }
            });
        });
        assert!(keep_open);
        assert!(!reported_close(&output));
    }
    assert!(ctx.memory(|m| m.focused().is_none()));
}

#[test]
fn focus_loss_cancels_activation_queued_for_close() {
    for (forward, same_batch) in [(true, true), (true, false), (false, true), (false, false)] {
        let ctx = context();
        let mut frame = sidebar_frames(&ctx);
        frame(tab());
        let mut events = if forward {
            frame(shift_tab());
            frame(vec![]);
            tab()
        } else {
            frame(tab());
            shift_tab()
        };
        events.extend([key(Key::Enter, true), key(Key::Enter, false)]);
        let mut loss = vec![Event::WindowFocused(false), Event::WindowFocused(true)];
        if same_batch {
            events.append(&mut loss);
        }
        assert!(frame(events).0);
        for events in [loss, vec![]] {
            let (open, section, output) = frame(events);
            assert!(open, "forward: {forward}, same batch: {same_batch}");
            assert!(!reported_close(&output));
            assert_eq!(section, SettingsSection::Appearance);
        }
    }
}

#[test]
fn down_from_close_skips_a_nearer_file_behind_settings() {
    let ctx = context();
    let file = egui::Id::new("file");
    let mut section = SettingsSection::Appearance;
    let mut icons = SvgIconManager::new();
    let mut keep_open = true;
    let mut file_rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(32.0, 12.0));
    for (step, events) in [
        vec![],
        vec![],
        vec![],
        tab(),
        vec![key(Key::ArrowDown, true)],
        vec![key(Key::Enter, true)],
    ]
    .into_iter()
    .enumerate()
    {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0))),
            events,
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            let pending = (step > 0).then(|| settings_window::disable_background(ui));
            assert!(!ui.interact(file_rect, file, egui::Sense::click()).clicked());
            if let Some(pending) = pending {
                settings_window::render_settings_backdrop(ui.ctx());
                pending.restore(ui.ctx());
                show_window(ui, &mut icons, &mut section, &mut keep_open);
            }
        });
        if step == 3 {
            let close = ctx
                .read_response(ctx.memory(|m| m.focused().unwrap()))
                .unwrap();
            file_rect =
                Rect::from_center_size(close.rect.center() + vec2(0.0, 25.0), file_rect.size());
        }
        assert!(!ctx.memory(|m| m.has_focus(file)));
    }
    assert!(keep_open);
    assert_eq!(section, SettingsSection::General);
}
