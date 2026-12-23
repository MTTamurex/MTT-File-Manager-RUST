use super::*;
use crate::app::copy_panel_state::CopyPanelState;
use crate::infrastructure::copy_engine::CopyRuntime;
use crate::ui::components::{copy_progress_panel, settings_ui};
use std::sync::atomic::Ordering::Relaxed;

fn input(events: Vec<Event>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1400., 900.))),
        predicted_dt: 0.25,
        events,
        ..Default::default()
    }
}

#[test]
fn only_window_moves_start_a_preview_with_standard_or_custom_headers() {
    for title_bar in [false, true] {
        let ctx = egui::Context::default();
        let draw = |events| {
            let mut rect = Rect::NOTHING;
            let mut handle = None;
            let _ = ctx.run_ui(input(events), |ui| {
                rect = egui::Window::new("Window")
                    .title_bar(title_bar)
                    .collapsible(false)
                    .default_pos(pos2(110., 140.))
                    .show(ui.ctx(), |ui| {
                        ui.set_min_size(vec2(320., 220.));
                        ui.interact(
                            ui.min_rect().shrink(80.),
                            ui.id().with("control"),
                            egui::Sense::drag(),
                        );
                    })
                    .unwrap()
                    .response
                    .rect;
                handle = ctx.dragged_id().and_then(|id| move_handle(&ctx, id));
            });
            (rect, handle)
        };
        for _ in 0..3 {
            draw(vec![]);
        }
        for (grab, moves) in [
            (Rect::center as fn(&Rect) -> _, false),
            (Rect::right_center, false),
            (|r| r.center_bottom() - vec2(0., 28.), !title_bar),
            (|r| r.center_top() + vec2(0., 16.), true),
        ] {
            let before = draw(vec![]).0;
            let start = grab(&before);
            let end = start + vec2(32., 0.);
            draw(vec![Event::PointerMoved(start)]);
            draw(vec![button(start, true)]);
            let (after, handle) = draw(vec![Event::PointerMoved(end)]);
            assert_eq!(handle.is_some(), moves, "title={title_bar} at {start:?}");
            if moves {
                assert!(after.left() > before.left());
            }
            draw(vec![button(end, false)]);
        }
    }
}

#[test]
#[ignore = "requires a Windows desktop with DWM cloaking"]
fn operation_drag_keeps_other_cutouts_and_restores_the_panel_on_release_or_cancel() {
    for operation in ["copy", "move", "delete"] {
        let owner = OffscreenWindow::new("Owner");
        let preview = OffscreenWindow::new(native::TITLE);
        let ctx = settings_ui::context_with_icon_font();
        install_renderer(&ctx);
        let runtime = CopyRuntime::default();
        let sources = vec!["source/file.txt".into()];
        let job = match operation {
            "copy" => runtime.start(sources, "target".into()),
            "move" => runtime.start_move(sources, "target".into()),
            _ => runtime.start_delete(sources, false),
        };
        let mut panel = CopyPanelState::default();
        let video = Rect::from_min_max(pos2(840., 270.), pos2(1220., 600.));
        let mut draw = |events, cancel| {
            let mut cuts = Vec::new();
            let output = ctx.run_ui(input(events), |ui| {
                video_overlay::begin_frame(&ctx);
                video_overlay::set_video_rect(ui, video);
                egui::Area::new("other".into())
                    .fixed_pos(pos2(1110., 285.))
                    .show(&ctx, |ui| {
                        egui::Frame::new()
                            .fill(Color32::BLUE)
                            .corner_radius(4)
                            .show(ui, |ui| ui.set_min_size(vec2(80., 40.)));
                    });
                copy_progress_panel::show_for_test(&ctx, &runtime.jobs(), &mut panel);
                if cancel {
                    ctx.stop_dragging();
                }
                cuts = video_overlay::current_rects(&ctx, None, Some(owner.0));
            });
            if output.viewport_output.contains_key(&viewport_id()) {
                assert!(cuts.iter().any(|c| c.corner_radius == 4.));
            }
            let panel = cuts.iter().find(|c| c.corner_radius == 8.).copied();
            (panel, output.viewport_output.contains_key(&viewport_id()))
        };
        for _ in 0..4 {
            draw(vec![], false);
        }
        let initial = draw(vec![], false).0.unwrap();
        assert!(initial.round_to_pixels);
        let start = initial.rect.center_top() + vec2(0., 22.);
        draw(vec![Event::PointerMoved(start)], false);
        let (cut, active) = draw(vec![button(start, true)], false);
        assert!(active && cut.is_some(), "{operation}");
        assert_eq!(native::active(owner.0).unwrap().hwnd, preview.0);
        let mut pos = start;
        for dx in [-10., -40., -180., -210., -80., 80., 20., -40.] {
            pos = start + vec2(dx, 0.);
            let (cut, active) = draw(vec![Event::PointerMoved(pos)], false);
            assert!(active && cut.is_none(), "{operation} {dx}");
        }
        let (cut, active) = if operation == "delete" {
            draw(vec![], true)
        } else {
            draw(vec![button(pos, false)], false)
        };
        assert!(active);
        let restored = cut.unwrap();
        assert_eq!(restored.rect.right(), initial.rect.right() - 40.);
        assert!(restored.round_to_pixels);
        assert!(!job.operation.progress.is_cancelled());
        draw(vec![Event::PointerMoved(pos2(1., 1.))], false);
        assert!(!draw(vec![], false).1);
    }
}

#[test]
#[ignore = "requires a Windows desktop with DWM cloaking"]
fn deferred_redraw_shows_current_copy_progress_while_held() {
    let owner = OffscreenWindow::new("Owner");
    let preview = OffscreenWindow::new(native::TITLE);
    let ctx = settings_ui::context_with_icon_font();
    install_renderer(&ctx);
    let runtime = CopyRuntime::default();
    let job = runtime.start(vec!["source/file.txt".into()], "target".into());
    let progress = &job.operation.progress;
    let mut panel = CopyPanelState::default();
    let mut draw = |events| {
        let mut cuts = Vec::new();
        let output = ctx.run_ui(input(events), |ui| {
            video_overlay::begin_frame(&ctx);
            video_overlay::set_video_rect(ui, ui.max_rect());
            copy_progress_panel::show_for_test(&ctx, &runtime.jobs(), &mut panel);
            cuts = video_overlay::current_rects(&ctx, None, Some(owner.0));
        });
        (cuts, output)
    };
    for _ in 0..5 {
        draw(vec![]);
    }
    let rect = draw(vec![]).0[0].rect;
    let start = rect.center_top() + vec2(0., 22.);
    draw(vec![Event::PointerMoved(start)]);
    draw(vec![button(start, true)]);
    let redraw = |child: &egui::ViewportOutput| {
        let mut input = egui::RawInput {
            viewport_id: viewport_id(),
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                child.builder.inner_size.unwrap(),
            )),
            ..Default::default()
        };
        input.viewports.insert(viewport_id(), Default::default());
        let paint = child.viewport_ui_cb.as_ref().unwrap();
        ctx.run_ui(input, |ui| paint(ui))
    };
    let (_, output) = draw(vec![Event::PointerMoved(start - vec2(32., 0.))]);
    redraw(&output.viewport_output[&viewport_id()]);
    // Going from preparation to a progress bar changes the panel height.
    progress.copying.store(true, Relaxed);
    progress.total_bytes.store(100, Relaxed);
    for amount in [25, 75] {
        progress.bytes_copied.store(amount, Relaxed);
        let (cuts, output) = draw(vec![]);
        assert!(cuts.is_empty());
        let child = &output.viewport_output[&viewport_id()];
        assert_eq!(native::active(owner.0).unwrap().hwnd, preview.0);
        assert!(child.builder.inner_size.unwrap().y > rect.height());
        assert!(
            !child.repaint_delay.is_zero() && child.repaint_delay <= Duration::from_millis(100)
        );
        let image = redraw(child);
        let label = format!("{amount}%");
        assert!(image
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text == label)));
    }
}
