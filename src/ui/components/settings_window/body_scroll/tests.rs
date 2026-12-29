use super::*;

fn switch_page(
    ctx: &egui::Context,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> (egui::Rect, egui::Response) {
    use crate::ui::components::settings_ui::{toggle_switch, SettingRow};

    let mut result = None;
    let mut input = egui::RawInput {
        events,
        ..Default::default()
    };
    crate::ui::wheel::cancel_pending_scroll(ctx, &mut input);
    let _ = ctx.run_ui(input, |ui| {
        ui.set_max_size(size);
        let body = show(ui, |ui| {
            super::super::content_scroll::show(ui, |ui| {
                SettingRow::new("Previous").toggle(ui, &mut false);
                ui.add_space(380.0);
                let title = "Hide command bar";
                let switch =
                    SettingRow::new(title).show(ui, |ui| toggle_switch(ui, &mut false, title));
                ui.add_space(240.0);
                switch
            })
        });
        let viewport = body.inner_rect.intersect(body.inner.inner_rect);
        result = Some((viewport, body.inner.inner));
    });
    result.unwrap()
}

fn key_press(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn wheel(delta: egui::Vec2) -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        phase: egui::TouchPhase::Move,
        delta,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn arrow_navigation_reveals_the_command_bar_switch() {
    let ctx = egui::Context::default();
    let size = egui::vec2(460.0, 260.0);
    switch_page(&ctx, size, vec![key_press(egui::Key::Tab)]);
    let (viewport, switch) = switch_page(&ctx, size, vec![]);
    assert!(!viewport.intersects(switch.rect));
    switch_page(&ctx, size, vec![key_press(egui::Key::ArrowDown)]);
    for _ in 0..3 {
        switch_page(&ctx, size, vec![]);
    }
    let (viewport, switch) = switch_page(&ctx, size, vec![]);
    assert!(switch.has_focus());
    assert!(
        viewport.contains_rect(switch.rect),
        "{:?} outside {viewport:?}",
        switch.rect
    );
}

#[test]
fn command_bar_switch_respects_the_order_of_tab_and_wheel_input_in_one_frame() {
    for wheel_first in [true, false] {
        let ctx = egui::Context::default();
        let size = egui::vec2(320.0, 160.0);
        let (viewport, _) = switch_page(&ctx, size, vec![key_press(egui::Key::Tab)]);
        switch_page(
            &ctx,
            size,
            vec![egui::Event::PointerMoved(viewport.center())],
        );
        let mut events = vec![wheel(egui::vec2(260.0, 180.0)), key_press(egui::Key::Tab)];
        if !wheel_first {
            events.reverse();
        }
        switch_page(&ctx, size, events);
        // A small new wheel step must not resume the previous large gesture.
        let mut fresh = vec![wheel(egui::vec2(1.0, 0.0))];
        for _ in 0..10 {
            let (viewport, switch) = switch_page(&ctx, size, std::mem::take(&mut fresh));
            assert!(switch.has_focus());
            assert_eq!(viewport.contains_rect(switch.rect), wheel_first);
        }
    }
}

#[test]
fn resizing_reveals_the_focused_switch_but_manual_scrolling_still_works() {
    let ctx = egui::Context::default();
    let large = egui::vec2(880.0, 560.0);
    let small = egui::vec2(320.0, 160.0);
    let (_, switch) = switch_page(&ctx, large, vec![]);
    switch.request_focus();
    let (viewport, switch) = switch_page(&ctx, large, vec![]);
    assert!(viewport.contains_rect(switch.rect));
    for _ in 0..4 {
        switch_page(&ctx, small, vec![]);
    }
    let (viewport, switch) = switch_page(&ctx, small, vec![]);
    assert!(switch.has_focus());
    assert!(
        viewport.contains_rect(switch.rect),
        "{:?} outside {viewport:?}",
        switch.rect
    );

    for (delay, key) in [(1, egui::Key::Space), (20, egui::Key::Enter)] {
        switch_page(
            &ctx,
            small,
            vec![
                egui::Event::PointerMoved(viewport.center()),
                wheel(egui::vec2(260.0, 180.0)),
            ],
        );
        for _ in 0..delay {
            switch_page(&ctx, small, vec![]);
        }
        let (viewport, switch) = switch_page(&ctx, small, vec![]);
        assert!(switch.has_focus());
        assert!(!viewport.intersects(switch.rect));

        // Resume keyboard interaction both during and after wheel smoothing.
        let (_, switch) = switch_page(&ctx, small, vec![key_press(key)]);
        assert!(switch.changed());
        for _ in 0..20 {
            let (viewport, switch) = switch_page(&ctx, small, vec![]);
            assert!(
                viewport.contains_rect(switch.rect),
                "{key:?}: {:?} outside {viewport:?}",
                switch.rect
            );
        }
    }
}

#[test]
fn tab_reveals_the_command_bar_switch_inside_both_scroll_areas() {
    use crate::ui::components::settings_ui::{toggle_switch, SettingRow};

    for size in [
        egui::vec2(880.0, 500.0),
        egui::vec2(460.0, 260.0),
        egui::vec2(320.0, 160.0),
    ] {
        let ctx = egui::Context::default();
        let mut hidden = false;
        for frame in 0..15 {
            let mut input = egui::RawInput {
                time: Some(frame as f64 * 0.1),
                ..Default::default()
            };
            let key = match frame {
                2 | 3 => Some((egui::Key::Tab, egui::Modifiers::NONE)),
                7 | 8 => Some((egui::Key::Space, egui::Modifiers::NONE)),
                9 | 10 => Some((egui::Key::Tab, egui::Modifiers::SHIFT)),
                _ => None,
            };
            if let Some((key, modifiers)) = key {
                input.events.push(egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: matches!(frame, 2 | 7 | 9),
                    repeat: false,
                    modifiers,
                });
            }
            let _ = ctx.run_ui(input, |ui| {
                ui.set_max_size(size);
                let body = show(ui, |ui| {
                    super::super::content_scroll::show(ui, |ui| {
                        let previous = ui.button("Previous");
                        if frame == 1 {
                            previous.request_focus();
                        }
                        ui.add_space(640.0);
                        let title = "Hide command bar";
                        let switch = SettingRow::new(title)
                            .show(ui, |ui| toggle_switch(ui, &mut hidden, title));
                        ui.add_space(64.0);
                        (previous, switch)
                    })
                });
                let viewport = body.inner_rect.intersect(body.inner.inner_rect);
                let (previous, switch) = body.inner.inner;
                if frame == 1 {
                    assert!(!viewport.intersects(switch.rect));
                }
                if frame == 6 || frame == 14 {
                    let target = if frame == 6 { switch } else { previous };
                    assert!(target.has_focus());
                    assert!(
                        viewport.contains_rect(target.rect),
                        "{size:?}: {:?} outside {viewport:?}",
                        target.rect
                    );
                }
            });
        }
        assert!(hidden);
    }
}

#[test]
fn shift_tab_and_arrows_keep_the_focused_sidebar_entry_in_view() {
    use super::super::{render_settings_sidebar, SettingsSection, SIDEBAR_WIDTH};
    use crate::ui::components::settings_ui::{self, SettingRow};

    let ctx = settings_ui::context_with_icon_font();
    let mut section = SettingsSection::General;
    let mut hidden = false;
    for frame in 0..18 {
        let mut input = egui::RawInput {
            time: Some(frame as f64 * 0.1),
            ..Default::default()
        };
        if frame == 0 {
            // The pointer stays over the sidebar as the content receives focus.
            input.events.extend([
                egui::Event::PointerMoved(egui::pos2(30.0, 80.0)),
                wheel(egui::vec2(260.0, 180.0)),
            ]);
        } else if frame == 4 {
            input.events.push(egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::SHIFT,
            });
        } else if (9..15).contains(&frame) {
            input.events.push(key_press(egui::Key::ArrowUp));
        }
        let _ = ctx.run_ui(input, |ui| {
            ui.set_max_size(egui::vec2(320.0, 180.0));
            let body = show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    let sidebar = ui.vertical(|ui| {
                        ui.set_width(SIDEBAR_WIDTH);
                        render_settings_sidebar(ui, &mut section);
                    });
                    ui.vertical(|ui| {
                        super::super::content_scroll::show(ui, |ui| {
                            let title = "Hide command bar";
                            let switch = SettingRow::new(title)
                                .show(ui, |ui| settings_ui::toggle_switch(ui, &mut hidden, title));
                            if frame == 1 {
                                switch.request_focus();
                            }
                        });
                    });
                    sidebar.response.rect
                })
                .inner
            });
            if matches!(frame, 3 | 8 | 17) {
                let id = ui.memory(|m| m.focused()).unwrap();
                let target = ui.ctx().read_response(id).unwrap();
                assert_eq!(body.inner.contains_rect(target.rect), frame != 3);
                assert!(
                    body.inner_rect.contains_rect(target.rect),
                    "{frame}: {:?} outside {:?}",
                    target.rect,
                    body.inner_rect
                );
            }
        });
    }
}

#[test]
fn small_windows_scroll_both_axes_without_expanding_the_window_or_moving_the_header() {
    for size in [egui::vec2(320.0, 240.0), egui::vec2(520.0, 300.0)] {
        let ctx = egui::Context::default();
        let mut header = egui::Rect::NOTHING;
        let mut offset = egui::Vec2::ZERO;
        let mut viewport = egui::Rect::NOTHING;
        for frame in 0..8 {
            let events = if frame == 4 {
                vec![
                    egui::Event::PointerMoved(viewport.center()),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        phase: egui::TouchPhase::Move,
                        delta: egui::vec2(-100.0, -80.0),
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            } else {
                vec![]
            };
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 900.0),
                    )),
                    time: Some(frame as f64 * 0.1),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let response = super::super::geometry::window(ui.ctx(), None)
                        .fixed_size(size)
                        .show(ui.ctx(), |ui| {
                            let current_header = ui
                                .allocate_exact_size(
                                    egui::vec2(ui.available_width(), 48.0),
                                    egui::Sense::hover(),
                                )
                                .0;
                            if frame == 3 {
                                header = current_header;
                            } else if frame > 3 {
                                assert_eq!(
                                    current_header, header,
                                    "scrolling must not move the header"
                                );
                            }
                            let output = show(ui, |ui| {
                                ui.allocate_space(ui.available_size());
                            });
                            viewport = output.inner_rect;
                            offset = output.state.offset;
                            assert!(
                                output.content_size.x >= 700.0 && output.content_size.y >= 420.0
                            );
                            assert!(
                                viewport.width() <= size.x && viewport.height() <= size.y - 48.0
                            );
                        })
                        .unwrap();
                    assert!(response.response.rect.width() <= size.x + 20.0);
                    assert!(response.response.rect.height() <= size.y + 20.0);
                },
            );
        }
        assert!(
            offset.x > 0.0 && offset.y > 0.0,
            "both axes must scroll: {offset:?}"
        );
    }
}

#[test]
fn large_windows_do_not_scroll_when_the_layout_fits() {
    let ctx = egui::Context::default();
    for _ in 0..4 {
        let _ = ctx.run_ui(Default::default(), |ui| {
            ui.set_max_size(egui::vec2(900.0, 700.0));
            let output = show(ui, |ui| {
                ui.allocate_space(ui.available_size());
            });
            assert_eq!(output.state.offset, egui::Vec2::ZERO);
            assert!(output.content_size.x <= output.inner_rect.width() + 1.0);
            assert!(output.content_size.y <= output.inner_rect.height() + 1.0);
        });
    }
}
