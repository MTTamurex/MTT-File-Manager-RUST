use super::*;
use crate::infrastructure::copy_engine::CopyRuntime;
use crate::ui::components::settings_ui::context_with_icon_font;
use std::path::PathBuf;

mod actions;
mod cleanup;
mod closing;
mod decision_layout;
mod failures;
mod geometry;
mod handoff;
mod keyboard;
mod layers;
mod placement;
mod presentation;
mod settings;
mod transitions;

struct Text {
    value: String,
    rect: egui::Rect,
    clip: egui::Rect,
}

fn visible(texts: &[Text], label: &str) -> bool {
    texts
        .iter()
        .any(|text| text.value == label && text.clip.contains_rect(text.rect))
}

fn collect(shape: &egui::epaint::Shape, clip: egui::Rect, texts: &mut Vec<Text>) {
    match shape {
        egui::epaint::Shape::Text(text) => texts.push(Text {
            value: text.galley.job.text.clone(),
            rect: text.galley.rect.translate(text.pos.to_vec2()),
            clip,
        }),
        egui::epaint::Shape::Vec(shapes) => {
            for shape in shapes {
                collect(shape, clip, texts);
            }
        }
        _ => {}
    }
}

fn draw(
    ctx: &egui::Context,
    runtime: &CopyRuntime,
    panel: &mut CopyPanelState,
    size: egui::Vec2,
) -> Vec<Text> {
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        },
        |ui| {
            show(ui.ctx(), &runtime.jobs(), panel);
        },
    );
    let mut texts = Vec::new();
    for shape in output.shapes {
        collect(&shape.shape, shape.clip_rect, &mut texts);
    }
    texts
}

fn settle(
    ctx: &egui::Context,
    runtime: &CopyRuntime,
    panel: &mut CopyPanelState,
    size: egui::Vec2,
) -> Vec<Text> {
    for _ in 0..8 {
        draw(ctx, runtime, panel, size);
    }
    draw(ctx, runtime, panel, size)
}

#[test]
fn full_window_keeps_the_minimize_row_and_copy_controls_visible() {
    for (size, scale) in [
        (egui::vec2(1200.0, 900.0), 1.0),
        (egui::vec2(1200.0, 900.0), 2.0),
        (egui::vec2(600.0, 1000.0), 1.0),
    ] {
        let ctx = context_with_icon_font();
        crate::ui::interface_scale::apply(&ctx, scale);
        let runtime = CopyRuntime::default();
        let _job = runtime.start(
            vec![PathBuf::from("source/file.txt")],
            PathBuf::from("target"),
        );
        let mut panel = CopyPanelState::default();
        for _ in 0..8 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        let texts = draw(&ctx, &runtime, &mut panel, size);
        let window = ctx
            .memory(|memory| memory.area_rect(egui::Id::new(WINDOW_ID)))
            .unwrap();
        let minimize = ctx
            .read_response(egui::Id::new(controls::MINIMIZE_ID))
            .unwrap();
        assert!(
            minimize.rect.top() - window.top() < 90.0,
            "Minimize row consumed the window height: {window:?}, {:?}",
            minimize.rect
        );
        for key in [
            "copy_engine.preparing",
            "operation_ui.more",
            "copy_engine.pause",
            "copy_engine.cancel",
        ] {
            let label = t!(key);
            let text = texts.iter().find(|text| text.value == label).unwrap();
            assert!(
                text.clip.contains_rect(text.rect),
                "Control is clipped: {label}"
            );
            assert!(
                ctx.viewport_rect().contains_rect(text.rect),
                "Control is outside viewport: {label}"
            );
        }
        assert!(
            window.height() <= ctx.viewport_rect().height(),
            "Window grows beyond the viewport: {window:?}"
        );
    }
}

#[test]
fn completed_window_shows_total_time_without_live_metrics() {
    use crate::infrastructure::copy_engine::{Outcome, OutcomeKind};
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let job = runtime.start(
        vec![PathBuf::from("source/file.txt")],
        PathBuf::from("target"),
    );
    job.finish(Outcome {
        kind: OutcomeKind::Completed,
        message: None,
    });
    let elapsed = job.operation.elapsed();
    let mut panel = CopyPanelState::default();
    let size = egui::vec2(1200.0, 900.0);
    for _ in 0..8 {
        draw(&ctx, &runtime, &mut panel, size);
    }
    let texts = draw(&ctx, &runtime, &mut panel, size);
    for key in [
        "copy_engine.total_time",
        "operation_ui.close",
        "copy_engine.completed",
    ] {
        let label = t!(key);
        let text = texts.iter().find(|text| text.value == label).unwrap();
        assert!(text.clip.contains_rect(text.rect), "Clipped label: {label}");
    }
    assert!(!texts
        .iter()
        .any(|text| text.value == t!("copy_engine.elapsed")
            || text.value == t!("copy_engine.remaining")
            || text.value.contains("MiB/s")
            || text.value.contains('%')));
    assert!(texts
        .iter()
        .any(|text| text.value == super::super::format_duration(elapsed)));
    assert_eq!(job.operation.elapsed(), elapsed);
}

#[test]
fn oversized_cached_geometry_does_not_hide_the_copy_controls() {
    let ctx = context_with_icon_font();
    let size = egui::vec2(1200.0, 900.0);
    let _ = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        },
        |ui| {
            // Reproduce old oversized content without clearing any window memory.
            egui::Window::new("Sizing fixture")
                .id(egui::Id::new(WINDOW_ID))
                .default_pos(egui::pos2(30.0, 30.0))
                .show(ui.ctx(), |ui| {
                    ui.allocate_space(egui::vec2(500.0, 2400.0));
                });
        },
    );
    assert!(
        ctx.memory(|memory| memory.area_rect(egui::Id::new(WINDOW_ID)))
            .unwrap()
            .height()
            > size.y
    );
    let runtime = CopyRuntime::default();
    let _job = runtime.start(
        vec![PathBuf::from("source/file.txt")],
        PathBuf::from("target"),
    );
    let mut panel = CopyPanelState::default();
    for _ in 0..8 {
        draw(&ctx, &runtime, &mut panel, size);
    }
    let texts = draw(&ctx, &runtime, &mut panel, size);
    let window = ctx
        .memory(|memory| memory.area_rect(egui::Id::new(WINDOW_ID)))
        .unwrap();
    assert!(window.height() <= size.y);
    for key in ["copy_engine.pause", "copy_engine.cancel"] {
        let label = t!(key);
        let text = texts.iter().find(|text| text.value == label).unwrap();
        assert!(
            text.clip.contains_rect(text.rect),
            "Control is clipped: {label}"
        );
        assert!(
            ctx.viewport_rect().contains_rect(text.rect),
            "Control is outside viewport: {label}"
        );
    }
}

#[test]
fn full_window_minimize_button_still_works_after_bounding_the_header() {
    let ctx = context_with_icon_font();
    let size = egui::vec2(1200.0, 900.0);
    let runtime = CopyRuntime::default();
    let job = runtime.start(
        vec![PathBuf::from("source/file.txt")],
        PathBuf::from("target"),
    );
    let _moving = runtime.start_move(
        vec![PathBuf::from("source/other.txt")],
        PathBuf::from("target"),
    );
    let _deleting = runtime.start_delete(vec![PathBuf::from("source/removed.txt")], false);
    let mut panel = CopyPanelState::default();
    for _ in 0..4 {
        draw(&ctx, &runtime, &mut panel, size);
    }
    draw(&ctx, &runtime, &mut panel, size);
    let pos = ctx
        .read_response(egui::Id::new(controls::MINIMIZE_ID))
        .unwrap()
        .rect
        .center();
    click(&ctx, &runtime, &mut panel, size, pos);
    assert!(panel.minimized);
    assert!(!job.operation.progress.is_cancelled());
    assert!(job.operation.outcome().is_none());
    assert!(runtime
        .jobs()
        .iter()
        .all(|(_, job)| !job.progress.is_cancelled() && job.outcome().is_none()));
}

fn click(
    ctx: &egui::Context,
    runtime: &CopyRuntime,
    panel: &mut CopyPanelState,
    size: egui::Vec2,
    pos: egui::Pos2,
) {
    for pressed in [true, false] {
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events: vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                show(ui.ctx(), &runtime.jobs(), panel);
            },
        );
    }
}
