use super::*;

fn render_resize_handles(
    ctx: &egui::Context,
    region: egui::Rect,
    mode: SidebarMode,
    preview: bool,
    layout: &mut LayoutState,
) {
    let mut tabs = Default::default();
    docks::Docks::measure(region.width(), mode, preview, layout, tabs, false)
        .resize(ctx, region, mode, layout, &mut tabs);
}

pub(super) fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn resize_handle_stays_between_top_bars_and_status_bar_as_they_change_size() {
    let ctx = egui::Context::default();
    for (top, bottom) in [(128.0, 576.0), (82.0, 576.0), (128.0, 552.0)] {
        let region = egui::Rect::from_min_max(egui::pos2(0.0, top), egui::pos2(800.0, bottom));
        let _ = ctx.run_ui(Default::default(), |ui| {
            let response = resize_handle(ui.ctx(), "test_resize", region, 200.0).unwrap();
            assert_eq!(response.interact_rect.y_range(), region.y_range());
            assert_eq!(response.rect.center().x, 200.0);
        });
    }
}

#[test]
fn tab_skips_the_invisible_resize_handles_with_or_without_the_command_bar() {
    for top in [82.0, 128.0] {
        let ctx = egui::Context::default();
        let mut layout = LayoutState::default();
        for frame in 0..3 {
            let mut input = egui::RawInput::default();
            if frame == 2 {
                input.events.push(egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let _ = ctx.run_ui(input, |ui| {
                egui::Panel::top("top").exact_size(top).show(ui, |ui| {
                    let action = ui.button("Last action");
                    if frame == 1 {
                        action.request_focus();
                    }
                });
                render_resize_handles(
                    ui.ctx(),
                    ui.available_rect_before_wrap(),
                    SidebarMode::Normal,
                    true,
                    &mut layout,
                );
                let row = ui.button("First sidebar entry");
                if frame == 2 {
                    assert!(row.has_focus(), "top: {top}");
                }
            });
        }
    }
}

#[test]
fn offscreen_divider_does_not_block_the_visible_panel_after_zooming() {
    let ctx = egui::Context::default();
    let id = "zoomed_resize";
    for top in [128.0, 82.0, 128.0] {
        let region = egui::Rect::from_min_max(egui::pos2(0.0, top), egui::pos2(400.0, 236.0));
        let _ = ctx.run_ui(Default::default(), |ui| {
            let edge = region.right() - RIGHT_SIDEBAR_MAX;
            assert!(resize_handle(ui.ctx(), id, region, edge).is_none());
        });
        let point = region.left_center() + egui::vec2(40.0, 0.0);
        let layer = ctx.layer_id_at(point).map(|layer| layer.id);
        assert_ne!(layer, Some(egui::Id::new(id)));
    }
}

#[test]
fn clipped_preview_divider_does_not_intercept_sidebar_clicks() {
    let ctx = egui::Context::default();
    let mut layout = LayoutState::default();
    let mut clicks = 0;
    for top in [128.0, 82.0, 128.0] {
        let pos = egui::pos2(100.0, top + 20.0);
        for pressed in [None, None, Some(true), Some(false)] {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 260.0),
                )),
                ..Default::default()
            };
            if let Some(pressed) = pressed {
                input.events.push(egui::Event::PointerMoved(pos));
                input.events.push(button(pos, pressed));
            }
            let _ = ctx.run_ui(input, |ui| {
                egui::Panel::top("top").exact_size(top).show(ui, |_| {});
                render_resize_handles(
                    ui.ctx(),
                    ui.available_rect_before_wrap(),
                    SidebarMode::Normal,
                    true,
                    &mut layout,
                );
                egui::Panel::left("sidebar")
                    .exact_size(layout.sidebar_left_width)
                    .resizable(false)
                    .show(ui, |ui| {
                        let (_, row) = crate::ui::sidebar::allocate_sidebar_viewport_row(
                            ui,
                            ui.available_width(),
                            32.0,
                            egui::Sense::click(),
                        );
                        clicks += usize::from(row.clicked());
                    });
                egui::Panel::right("preview_panel")
                    .exact_size(layout.sidebar_right_width)
                    .resizable(false)
                    .show(ui, |_| {});
            });
        }
    }
    assert_eq!(clicks, 3);
}

#[test]
fn overlay_rows_receive_clicks_above_the_opposite_divider() {
    use autohide::OverlaySide::{Left, Right};

    for (side, mode, x, expected) in [
        (Left, SidebarMode::AutoHide, 150.0, (200.0, 280.0)),
        (Right, SidebarMode::Normal, 200.0, (220.0, 300.0)),
    ] {
        let ctx = egui::Context::default();
        let mut layout = LayoutState::default();
        let region = egui::Rect::from_min_max(egui::pos2(0.0, 82.0), egui::pos2(450.0, 400.0));
        let overlay = match side {
            Left | autohide::OverlaySide::Tabs => region.split_left_right_at_x(200.0).0,
            Right => region.split_left_right_at_x(150.0).1,
        };
        let mut frame = |open, events| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut clicked = false;
            let _ = ctx.run_ui(input, |ui| {
                render_resize_handles(ui.ctx(), region, mode, side == Left, &mut layout);
                if open {
                    assert_eq!(
                        (layout.sidebar_left_width, layout.sidebar_right_width),
                        (200.0, 300.0)
                    );
                    let contents = |ui: &mut egui::Ui| {
                        let size = egui::vec2(ui.available_width(), 32.0);
                        let (_, row) = ui.allocate_exact_size(size, egui::Sense::click());
                        clicked |= row.clicked();
                    };
                    autohide::show_overlay(
                        ui,
                        "overlay",
                        side,
                        overlay,
                        egui::Frame::NONE,
                        contents,
                    );
                }
            });
            clicked
        };
        let pos = egui::pos2(x, 100.0);
        frame(true, vec![]);
        frame(true, vec![egui::Event::PointerMoved(pos)]);
        frame(true, vec![button(pos, true)]);
        assert!(frame(true, vec![button(pos, false)]), "{side:?}");

        // A press on the overlay still belongs to it after a quick move out.
        let outside = egui::pos2(if side == Left { 220.0 } else { 130.0 }, pos.y);
        frame(
            true,
            vec![button(pos, true), egui::Event::PointerMoved(outside)],
        );
        frame(true, vec![button(outside, false)]);

        // The same spot should resize the docked panel once the overlay closes.
        frame(false, vec![]);
        frame(false, vec![button(pos, true)]);
        frame(false, vec![button(pos + egui::vec2(20.0, 0.0), false)]);
        assert_eq!(
            (layout.sidebar_left_width, layout.sidebar_right_width),
            expected
        );
    }
}

#[test]
fn crossing_a_divider_in_the_press_frame_does_not_start_a_resize() {
    for x in [200.0, 500.0] {
        let divider = egui::pos2(x, 100.0);
        for origin in [divider - egui::vec2(24.0, 0.0), egui::pos2(x, 74.0)] {
            let mut frame = resize_frames();
            frame(vec![]);
            frame(vec![egui::Event::PointerMoved(origin)]);
            let end = divider + egui::vec2(20.0, 0.0);
            for events in [
                vec![button(origin, true), egui::Event::PointerMoved(divider)],
                vec![egui::Event::PointerMoved(end)],
                vec![button(end, false)],
            ] {
                assert_eq!(frame(events), (200.0, 300.0), "origin: {origin:?}");
            }
        }
    }
}

#[test]
fn grabbing_a_divider_and_moving_in_the_same_frame_keeps_the_grab_offset() {
    for (x, moved, released) in [
        (202.0, (224.0, 300.0), (230.0, 300.0)),
        (498.0, (200.0, 276.0), (200.0, 270.0)),
    ] {
        let mut frame = resize_frames();
        let start = egui::pos2(x, 100.0);
        frame(vec![]);
        frame(vec![egui::Event::PointerMoved(start)]);
        let motion = egui::Event::PointerMoved(start + egui::vec2(24.0, 0.0));
        assert_eq!(frame(vec![button(start, true), motion]), moved);
        let release = button(start + egui::vec2(30.0, 0.0), false);
        assert_eq!(frame(vec![release]), released);
    }
}

#[test]
fn an_interrupted_divider_drag_requires_a_new_press() {
    use egui::Event::{PointerMoved, WindowFocused};

    for (x, expected) in [(200.0, (210.0, 300.0)), (500.0, (200.0, 290.0))] {
        let start = egui::pos2(x, 100.0);
        let end = start + egui::vec2(40.0, 0.0);
        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let refocus = vec![WindowFocused(false), WindowFocused(true)];
        for (mut interruption, release_now) in [
            (refocus.clone(), false),
            (refocus, true),
            (vec![escape], true),
        ] {
            let mut frame = resize_frames();
            frame(vec![]);
            frame(vec![PointerMoved(start)]);
            frame(vec![button(start, true)]);
            if !release_now {
                interruption.push(PointerMoved(end));
                assert_eq!(frame(std::mem::take(&mut interruption)), (200.0, 300.0));
            }
            interruption.push(button(end, false));
            assert_eq!(frame(interruption), (200.0, 300.0));
            frame(vec![PointerMoved(start), button(start, true)]);
            assert_eq!(
                frame(vec![button(start + egui::vec2(10.0, 0.0), false)]),
                expected
            );
        }
    }
}

fn resize_frames() -> impl FnMut(Vec<egui::Event>) -> (f32, f32) {
    let ctx = egui::Context::default();
    let mut layout = LayoutState::default();
    let region = egui::Rect::from_min_max(egui::pos2(0.0, 82.0), egui::pos2(800.0, 496.0));
    move |events| {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            render_resize_handles(ui.ctx(), region, SidebarMode::Normal, true, &mut layout);
            ui.interact(region, ui.id().with("files"), egui::Sense::click_and_drag());
        });
        (layout.sidebar_left_width, layout.sidebar_right_width)
    }
}

#[test]
fn secondary_button_drag_in_the_reclaimed_row_preserves_panel_widths() {
    for x in [200.0, 500.0] {
        let mut frame = resize_frames();
        let start = egui::pos2(x, 100.0);
        let end = start + egui::vec2(20.0, 0.0);
        let secondary = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![],
            vec![egui::Event::PointerMoved(start)],
            vec![secondary(start, true)],
            vec![egui::Event::PointerMoved(end)],
            vec![secondary(end, false)],
        ] {
            assert_eq!(frame(events), (200.0, 300.0));
        }
    }
}

#[test]
fn dividers_in_the_reclaimed_row_only_follow_motion_during_the_drag() {
    use SidebarMode::{AutoHide, Compact, Normal};

    for (mode, width, grab_x, during, after) in [
        (Normal, 800.0, 200.0, (215.0, 300.0), (220.0, 300.0)),
        (Normal, 400.0, 202.0, (215.0, 300.0), (220.0, 300.0)),
        (Normal, 800.0, 500.0, (200.0, 285.0), (200.0, 280.0)),
        (AutoHide, 400.0, 100.0, (200.0, 285.0), (200.0, 280.0)),
        (Compact, 340.0, 57.0, (200.0, 269.0), (200.0, 264.0)),
    ] {
        let ctx = egui::Context::default();
        let mut layout = LayoutState::default();
        let mut frame = |top, events| {
            let region = egui::Rect::from_min_max(egui::pos2(0.0, top), egui::pos2(width, 496.0));
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                render_resize_handles(ui.ctx(), region, mode, true, &mut layout);
                ui.interact(region, ui.id().with("files"), egui::Sense::click_and_drag());
            });
            (layout.sidebar_left_width, layout.sidebar_right_width)
        };
        frame(128.0, vec![]);
        let original = egui::pos2(grab_x, 150.0);
        frame(128.0, vec![egui::Event::PointerMoved(original)]);
        frame(128.0, vec![button(original, true)]);
        // Opening settings by keyboard interrupts a drag before hiding the bar.
        let _ = ctx.run_ui(Default::default(), |ui| {
            crate::ui::components::settings_window::render_settings_backdrop(ui.ctx());
        });
        let previous = egui::pos2(160.0, 220.0);
        assert_eq!(frame(82.0, vec![button(previous, false)]), (200.0, 300.0));
        let start = egui::pos2(grab_x, 100.0);
        let end = start + egui::vec2(20.0, 0.0);
        let press = vec![egui::Event::PointerMoved(start), button(start, true)];
        assert_eq!(frame(82.0, press), (200.0, 300.0));
        // The pointer can go beyond the width limits and return before release.
        for x in [40.0, width + 30.0] {
            frame(82.0, vec![egui::Event::PointerMoved(egui::pos2(x, 100.0))]);
        }
        let moved = egui::Event::PointerMoved(start + egui::vec2(15.0, 0.0));
        assert_eq!(frame(82.0, vec![moved]), during, "{mode:?}");
        let release = vec![button(end, false), egui::Event::PointerMoved(previous)];
        assert_eq!(frame(82.0, release), after, "{mode:?}");
    }
}
