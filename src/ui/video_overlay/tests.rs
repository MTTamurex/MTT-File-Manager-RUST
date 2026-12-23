use super::*;

const VIDEO: egui::Rect = egui::Rect::from_min_max(egui::pos2(400., 100.), egui::pos2(600., 220.));

fn pass(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    mut show: impl FnMut(&mut egui::Ui),
) -> (Vec<VideoOverlay>, egui::FullOutput) {
    let mut overlays = Vec::new();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800., 600.),
        )),
        predicted_dt: 0.25,
        events,
        ..Default::default()
    };
    let output = ctx.run_ui(input, |ui| {
        begin_frame(ctx);
        show(ui);
        overlays = current_rects(ctx, None, None);
    });
    (overlays, output)
}

/// Settles sizing and fade-in passes.
fn settled(ctx: &egui::Context, mut show: impl FnMut(&mut egui::Ui)) -> Vec<VideoOverlay> {
    for _ in 0..3 {
        pass(ctx, vec![], &mut show);
    }
    pass(ctx, vec![], show).0
}

fn window(order: egui::Order, pos: egui::Pos2) -> egui::Window<'static> {
    egui::Window::new("window")
        .id("window".into())
        .order(order)
        .frame(
            egui::Frame::new()
                .fill(egui::Color32::RED)
                .corner_radius(10),
        )
        .title_bar(false)
        .default_rect(egui::Rect::from_min_size(pos, egui::vec2(200., 200.)))
}

fn fill(ui: &mut egui::Ui) {
    ui.allocate_space(ui.available_size());
}

#[test]
fn window_stays_above_the_video_while_dragged_and_resized_until_it_closes() {
    let ctx = egui::Context::default();
    let show = |ui: &mut egui::Ui| {
        set_video_rect(ui, VIDEO);
        // Like the settings: resizing moves the rectangle around a pivot.
        window(egui::Order::Foreground, egui::pos2(100., 60.))
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(egui::pos2(200., 160.))
            .show(ui.ctx(), fill);
    };
    assert!(settled(&ctx, show).is_empty());

    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let area = || ctx.memory(|memory| memory.area_rect("window")).unwrap();
    // Drag the body over the video, then the right edge farther across it.
    for grab in [egui::Rect::center, egui::Rect::right_center] {
        let from = grab(&area());
        pass(&ctx, vec![egui::Event::PointerMoved(from)], show);
        pass(&ctx, vec![button(from, true)], show);
        for step in 1..=6 {
            let to = from + egui::vec2(25. * step as f32, 0.);
            let (overlays, output) = pass(&ctx, vec![egui::Event::PointerMoved(to)], show);
            let painted = output.shapes.iter().find_map(|entry| match &entry.shape {
                Shape::Rect(frame) if frame.fill == egui::Color32::RED => Some(frame.rect),
                _ => None,
            });
            let expected = painted.filter(|rect| rect.intersect(VIDEO).is_positive());
            let cut = overlays.iter().map(|cut| cut.rect).collect::<Vec<_>>();
            assert_eq!(cut, Vec::from_iter(expected));
            assert!(overlays.iter().all(|cut| cut.corner_radius == 10.));
        }
        pass(&ctx, vec![button(from + egui::vec2(150., 0.), false)], show);
    }
    assert!(
        area().left() > 200. && area().width() > 300.,
        "{:?}",
        area()
    );
    assert_eq!(settled(&ctx, show).len(), 1);

    assert!(pass(&ctx, vec![], |ui| set_video_rect(ui, VIDEO))
        .0
        .is_empty());
}

#[test]
fn only_movable_window_cutouts_snap_to_the_painted_edges() {
    let ctx = egui::Context::default();
    ctx.set_zoom_factor(1.25);
    let overlays = settled(&ctx, |ui| {
        set_video_rect(ui, VIDEO);
        window(egui::Order::Middle, egui::pos2(300., 100.)).show(ui.ctx(), fill);
        egui::Area::new("fixed".into())
            .fixed_pos(egui::pos2(510., 100.))
            .show(ui.ctx(), |ui| {
                egui::Frame::new()
                    .fill(egui::Color32::BLUE)
                    .show(ui, |ui| ui.set_min_size(egui::vec2(60., 40.)));
            });
    });
    assert_eq!(overlays.len(), 2);
    assert!(overlays[0].round_to_pixels);
    assert!(!overlays[1].round_to_pixels);
}

#[test]
fn dialogs_and_notifications_are_cut_out_without_their_backdrop() {
    use crate::ui::components::{cleanup_modal_frame, settings_window};

    type Show = fn(&mut egui::Ui);
    let cases: [(&str, usize, Show); 6] = [
        ("backdrop", 0, |ui| {
            settings_window::render_settings_backdrop(ui.ctx());
        }),
        ("backdrop and window", 1, |ui| {
            settings_window::render_settings_backdrop(ui.ctx());
            window(egui::Order::Foreground, egui::pos2(300., 60.)).show(ui.ctx(), fill);
        }),
        ("operations", 1, |ui| {
            window(egui::Order::Middle, egui::pos2(300., 60.)).show(ui.ctx(), fill);
        }),
        ("modal", 1, |ui| {
            crate::ui::theme::effects::modal(ui.ctx(), egui::Id::new("modal"))
                .show(ui.ctx(), |ui| ui.set_min_size(egui::vec2(300., 400.)));
        }),
        ("card", 1, |ui| {
            let screen = ui.ctx().viewport_rect();
            cleanup_modal_frame::modal_frame(ui.ctx(), screen, 500., |ui| {
                ui.set_min_height(300.);
            });
        }),
        ("notification", 1, |ui| {
            egui::Area::new(egui::Id::new("toast"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(420., 180.))
                .show(ui.ctx(), |ui| {
                    let toast = egui::Rect::from_min_size(ui.cursor().min, [300., 60.].into());
                    ui.painter().rect_filled(toast, 8, egui::Color32::BLACK);
                });
        }),
    ];
    for (name, expected, show) in cases {
        // A fractional scale also rounds the size of the backdrop.
        for scale in [1., 1.15, 1.35] {
            let ctx = egui::Context::default();
            crate::ui::theme::apply_popup_style(&ctx);
            ctx.set_zoom_factor(scale);
            let overlays = settled(&ctx, |ui| {
                set_video_rect(ui, VIDEO);
                show(ui);
            });
            assert_eq!(overlays.len(), expected, "{name} at {scale}: {overlays:?}");
            let screen = ctx.viewport_rect();
            assert!(overlays.iter().all(|cut| cut.rect.width() < screen.width()));
        }
    }
}

#[test]
fn auto_hidden_panel_shows_its_video_below_the_windows_only() {
    let ctx = egui::Context::default();
    let panel = |ui: &egui::Ui, id: &str, left: f32, video: bool| {
        egui::Area::new(egui::Id::new(id))
            .order(egui::Order::Middle)
            .fixed_pos(egui::pos2(left, 40.))
            .show(ui.ctx(), |ui| {
                egui::Frame::new().fill(egui::Color32::BLUE).show(ui, |ui| {
                    ui.set_min_size(egui::vec2(240., 400.));
                    if video {
                        set_video_rect(ui, VIDEO);
                    }
                });
            });
    };
    assert!(settled(&ctx, |ui| panel(ui, "details", 380., true)).is_empty());
    for order in [egui::Order::Middle, egui::Order::Foreground] {
        let overlays = settled(&ctx, |ui| {
            panel(ui, "details", 380., true);
            window(order, egui::pos2(300., 60.)).show(ui.ctx(), fill);
        });
        assert_eq!(overlays.len(), 1, "{order:?}");
        assert_eq!(overlays[0].rect.left(), 300.);
    }
    // A panel below the details panel never hides the video.
    let below = egui::Context::default();
    let overlays = settled(&below, |ui| {
        panel(ui, "sidebar", 200., false);
        panel(ui, "details", 380., true);
    });
    assert!(overlays.is_empty());
}

#[test]
fn only_popups_crossing_video_lose_their_shadow_in_the_same_pass() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply_popup_style(&ctx);
    let shadow = ctx.global_style().visuals.popup_shadow;
    for video in [None, Some(30.), Some(240.), None] {
        let mut overlays = Vec::new();
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            begin_frame(&ctx);
            for x in [30, 240] {
                egui::Area::new(egui::Id::new(x))
                    .order(egui::Order::Foreground)
                    .fixed_pos(egui::pos2(x as f32, 30.))
                    .fade_in(false)
                    .show(&ctx, |ui| {
                        crate::ui::theme::effects::popup_frame(ui).show(ui, |ui| {
                            ui.set_min_size(egui::vec2(100., 40.));
                        });
                    });
            }
            if let Some(x) = video {
                set_video_rect(
                    ui,
                    egui::Rect::from_min_size(egui::pos2(x, 30.), egui::Vec2::splat(60.)),
                );
            }
            overlays = current_rects(&ctx, None, None);
        });
        assert_eq!(ctx.global_style().visuals.popup_shadow, shadow);
        assert_eq!(overlays.first().map(|cut| cut.rect.left()), video);
        let mut visible_shadows = 0;
        for entry in output.shapes {
            if let egui::Shape::Vec(parts) = entry.shape {
                if let [egui::Shape::Rect(s), egui::Shape::Rect(body)] = parts.as_slice() {
                    assert_eq!(s.fill.a() == 0, Some(body.rect.left()) == video);
                    visible_shadows += usize::from(s.fill.a() > 0);
                }
            }
        }
        if video.is_some() {
            assert_eq!(visible_shadows, 1);
        }
    }
}
