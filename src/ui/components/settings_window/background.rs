use eframe::egui;

fn scroll_cancel_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::new(("settings_scroll_cancel", viewport))
}

pub(crate) fn finish_input(ctx: &egui::Context) {
    use crate::infrastructure::windows::is_virtual_key_down;
    use egui::Key;

    // Let a menu process choices made before dismissal, then close it too.
    super::dismiss_popup(ctx);

    // Shift+Tab may have given focus to a menu row just before its popup
    // disappeared. Release it before the file view handles the next shortcut.
    ctx.memory_mut(|memory| {
        memory.move_focus(egui::FocusDirection::None);
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });

    // A repeat after dismissal can open a file or act on the selection.
    let (mut keys, scrolling, focused) = ctx.input(|input| {
        (
            input.keys_down.clone(),
            input.is_scrolling(),
            input.viewport().focused.unwrap_or(false),
        )
    });
    if focused {
        // egui-winit converts clipboard shortcuts (including Shift+Delete)
        // into clipboard events instead of reporting their key presses.
        for (vk, key) in [
            (0x43, Key::C),
            (0x56, Key::V),
            (0x58, Key::X),
            (0x2D, Key::Insert),
            (0x2E, Key::Delete),
        ] {
            if is_virtual_key_down(vk) {
                keys.insert(key);
            }
        }
    }
    crate::ui::components::copy_progress_panel::presentation::reserve_held_keys(ctx, keys);
    if scrolling {
        request_scroll_cancel(ctx);
    }
}

pub(super) fn request_scroll_cancel(ctx: &egui::Context) {
    let id = scroll_cancel_id(ctx.viewport_id());
    ctx.data_mut(|data| data.insert_temp(id, ()));
}

/// egui carries unprocessed wheel motion across frames. Cancel the old
/// gesture before it gets combined with the next wheel event.
pub(crate) fn cancel_pending_scroll(ctx: &egui::Context, input: &mut egui::RawInput) {
    let id = scroll_cancel_id(input.viewport_id);
    if ctx.data_mut(|data| data.remove_temp::<()>(id)).is_some() {
        input.events.insert(
            0,
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Cancel,
                delta: egui::Vec2::ZERO,
                modifiers: egui::Modifiers::NONE,
            },
        );
    }
}

#[must_use = "restore the input before rendering settings"]
pub(crate) struct SettingsInput {
    events: Vec<egui::Event>,
    scroll: egui::Vec2,
}

impl SettingsInput {
    pub(crate) fn restore(self, ctx: &egui::Context) {
        ctx.input_mut(|input| {
            input.events = self.events;
            input.smooth_scroll_delta = self.scroll;
        });
    }
}

/// Modal focus takes effect on the next pass, and AccessKit clicks can
/// bypass it. Disable the underlying widgets as soon as settings opens.
pub(crate) fn disable_background(ui: &mut egui::Ui) -> SettingsInput {
    // The backdrop already dims the main window.
    let opacity = ui.opacity();
    ui.disable();
    ui.set_opacity(opacity);

    ui.input_mut(|input| {
        // A drop over settings must not copy into the folder underneath.
        input.raw.hovered_files.clear();
        input.raw.dropped_files.clear();

        // TextEdit reads events before surrendering focus. The sidebar and
        // file views also read the wheel directly, even in a disabled Ui.
        SettingsInput {
            events: std::mem::take(&mut input.events),
            scroll: std::mem::take(&mut input.smooth_scroll_delta),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::components::copy_progress_panel::{filter_held_keys, key_reserved};
    use crate::ui::components::settings_window::render_settings_backdrop;

    fn key(key: egui::Key, pressed: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn close_with_escape(ctx: &egui::Context, event: egui::Event) {
        let mut editor = crate::app::shortcuts::ShortcutEditorState::default();
        let input = egui::RawInput {
            events: vec![event, key(egui::Key::Escape, true)],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            let pending = disable_background(ui);
            render_settings_backdrop(ui.ctx());
            pending.restore(ui.ctx());
            assert!(super::super::settings_escape_closes_window(
                ui.ctx(),
                &mut editor
            ));
            finish_input(ui.ctx());
        });
    }

    #[test]
    fn closing_settings_with_escape_does_not_pass_held_keys_to_files() {
        use crate::app::operations::navigation::keyboard::process_list_keyboard_input;
        use egui::Key;

        for held in [Key::Enter, Key::Space, Key::ArrowDown, Key::Delete, Key::V] {
            let ctx = egui::Context::default();
            close_with_escape(&ctx, key(held, true));
            for released in [false, true] {
                let mut input = egui::RawInput::default();
                if released {
                    input.events.push(key(held, false));
                }
                input.events.push(key(held, true));
                let text = match held {
                    Key::Space => Some(" "),
                    Key::V => Some("v"),
                    _ => None,
                };
                if let Some(text) = text {
                    input.events.push(egui::Event::Text(text.into()));
                }
                filter_held_keys(&ctx, &mut input);
                assert_eq!(key_reserved(&ctx, held), !released);
                let _ = ctx.run_ui(input, |ui| {
                    let nav = process_list_keyboard_input(ui, Some(0), 2, 24., 480., None);
                    assert_eq!(nav.enter_pressed, released && held == Key::Enter);
                    assert_eq!(
                        nav.new_index,
                        (released && held == Key::ArrowDown).then_some(1)
                    );
                    assert_eq!(ui.input(|i| i.key_pressed(held)), released);
                    if let Some(text) = text {
                        let event = egui::Event::Text(text.into());
                        assert_eq!(ui.input(|i| i.events.contains(&event)), released);
                    }
                });
            }
        }
    }

    #[test]
    fn held_keys_do_not_type_into_quick_search_on_other_keyboard_layouts() {
        use egui::{Event, Key};

        let ctx = egui::Context::default();
        // For a non-Latin layout egui-winit falls back to the physical key.
        close_with_escape(&ctx, key(Key::A, true));
        let repeat = [key(Key::A, true), Event::Text("ф".into())];
        let fresh = [
            key(Key::B, true),
            Event::Text("и".into()),
            key(Key::A, false),
            key(Key::A, true),
            Event::Text("ф".into()),
        ];
        let mut input = egui::RawInput {
            events: repeat.into_iter().chain(fresh.clone()).collect(),
            ..Default::default()
        };
        filter_held_keys(&ctx, &mut input);
        assert_eq!(input.events, fresh);
    }

    #[test]
    fn clipboard_shortcuts_held_on_close_require_a_fresh_press() {
        use egui::{Event, Key, Modifiers};

        for (held, modifiers, event) in [
            (Key::Delete, Modifiers::SHIFT, Event::Cut),
            // The modifier can be released before egui receives the batch.
            (Key::Delete, Modifiers::NONE, Event::Cut),
            (Key::X, Modifiers::CTRL, Event::Cut),
            (Key::C, Modifiers::CTRL, Event::Copy),
            (Key::Insert, Modifiers::CTRL, Event::Copy),
            (Key::Insert, Modifiers::SHIFT, Event::Paste("text".into())),
            (Key::V, Modifiers::CTRL, Event::Paste("text".into())),
        ] {
            let ctx = egui::Context::default();
            close_with_escape(&ctx, key(held, true));
            let release = key(held, false);
            let mut input = egui::RawInput {
                events: vec![event.clone(), release.clone(), event.clone()],
                modifiers,
                ..Default::default()
            };
            filter_held_keys(&ctx, &mut input);
            assert_eq!(input.events, [release, event]);
        }
    }

    #[test]
    fn closing_settings_stops_wheel_smoothing_before_the_first_new_scroll() {
        let wheel = |delta| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            phase: egui::TouchPhase::Move,
            delta,
            modifiers: egui::Modifiers::NONE,
        };
        let fresh = egui::vec2(1.0, 2.0);
        for delay in [0, 2] {
            let ctx = egui::Context::default();
            close_with_escape(&ctx, wheel(egui::vec2(-90.0, -140.0)));
            assert!(ctx.input(|i| i.is_scrolling()));
            for frame in 0..=delay {
                let mut input = egui::RawInput::default();
                let expected = if frame == delay {
                    input.events.push(wheel(fresh));
                    fresh
                } else {
                    egui::Vec2::ZERO
                };
                cancel_pending_scroll(&ctx, &mut input);
                filter_held_keys(&ctx, &mut input);
                let _ = ctx.run_ui(input, |ui| {
                    assert_eq!(ui.input(|i| i.smooth_scroll_delta()), expected);
                });
            }
        }
    }

    #[test]
    fn arrows_move_between_switches_even_with_a_closer_file_behind_them() {
        use crate::ui::components::settings_ui::toggle_switch;

        let ctx = egui::Context::default();
        let mut hidden = false;
        let mut recycle = false;
        for frame in 0..8 {
            let mut input = egui::RawInput::default();
            if let Some(pressed) = match frame {
                3 => Some(egui::Key::Tab),
                4 => Some(egui::Key::ArrowDown),
                5 => Some(egui::Key::Space),
                6 => Some(egui::Key::ArrowUp),
                7 => Some(egui::Key::Enter),
                _ => None,
            } {
                input
                    .events
                    .extend([key(pressed, true), key(pressed, false)]);
            }
            let _ = ctx.run_ui(input, |ui| {
                let pending = (frame > 0).then(|| disable_background(ui));
                let file = ui.interact(
                    egui::Rect::from_min_size(egui::pos2(80.0, 115.0), egui::vec2(40.0, 20.0)),
                    ui.id().with("file"),
                    egui::Sense::click(),
                );
                assert!(!file.clicked());
                if let Some(pending) = pending {
                    render_settings_backdrop(ui.ctx());
                    pending.restore(ui.ctx());
                    egui::Area::new(egui::Id::new("settings_controls"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(egui::pos2(80.0, 80.0))
                        .show(ui.ctx(), |ui| {
                            let previous = toggle_switch(ui, &mut recycle, "Recycle Bin");
                            ui.add_enabled_ui(false, |ui| {
                                let disabled = toggle_switch(ui, &mut false, "Unavailable");
                                assert!(!disabled.has_focus());
                            });
                            ui.add_space(24.0);
                            let switch = toggle_switch(ui, &mut hidden, "Hide command bar");
                            if matches!(frame, 3 | 7) {
                                assert!(previous.has_focus());
                            } else if frame == 5 {
                                assert!(switch.has_focus());
                            }
                        });
                }
            });
        }
        assert!(hidden);
        assert!(recycle);
    }

    #[test]
    fn opening_settings_keeps_input_out_of_the_focused_search_field() {
        let ctx = egui::Context::default();
        let mut query = String::new();
        let _ = ctx.run_ui(Default::default(), |ui| {
            ui.text_edit_singleline(&mut query).request_focus();
        });
        let input = egui::RawInput {
            events: vec![egui::Event::Text(" ".into())],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            let pending = disable_background(ui);
            let response = ui.text_edit_singleline(&mut query);
            assert!(!response.has_focus());
            assert!(!response.changed());
            render_settings_backdrop(ui.ctx());
            pending.restore(ui.ctx());
            ui.input(|input| assert_eq!(input.events, [egui::Event::Text(" ".into())]));
        });
        assert!(query.is_empty());
    }

    #[test]
    fn settings_block_external_file_drops_and_keep_the_switch_key() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            hovered_files: vec![egui::HoveredFile::default()],
            dropped_files: vec![egui::DroppedFile::default()],
            events: vec![egui::Event::Key {
                key: egui::Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            let pending = disable_background(ui);
            render_settings_backdrop(ui.ctx());
            pending.restore(ui.ctx());
            ui.input(|input| {
                assert!(input.raw.hovered_files.is_empty());
                assert!(input.raw.dropped_files.is_empty());
                assert!(input.key_pressed(egui::Key::Space));
            });
        });
    }

    #[test]
    fn only_settings_receives_the_raw_and_smoothed_wheel_motion() {
        use crate::ui::views::common::raw_wheel_delta;

        let ctx = egui::Context::default();
        let delta = egui::vec2(-12.0, -48.0);
        let input = egui::RawInput {
            events: vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Move,
                delta,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            let wheel = |i: &egui::InputState| (raw_wheel_delta(i, 400.0), i.smooth_scroll_delta());
            let original = ui.input(wheel);
            assert_eq!(original.0, delta);
            assert_ne!(original.1, egui::Vec2::ZERO);
            let pending = disable_background(ui);
            assert_eq!(ui.input(wheel), (egui::Vec2::ZERO, egui::Vec2::ZERO));
            pending.restore(ui.ctx());
            assert_eq!(ui.input(wheel), original);
        });
    }
}
