use super::*;
use crate::ui::{tab_bar::TabBackgrounds, tab_drag_preview::TabDragPreview};
use egui::{pos2, vec2, Event, PointerButton, Rect, Shape};

#[test]
fn lifted_tabs_keep_their_backing_through_the_drop_frame() {
    for backgrounds in [TabBackgrounds::main, TabBackgrounds::panel] {
        let ctx = egui::Context::default();
        theme::apply_theme_visuals(&ctx, ThemeMode::GitHubDark);
        simulate(&ctx, Effect::Glass, 100);
        let start = pos2(50., 24.);
        let end = pos2(180., 24.);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let strip = Rect::from_min_size(pos2(10., 10.), vec2(300., 28.));
        let frame = |events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let tabs = backgrounds(ui);
                    let mut preview = TabDragPreview::default();
                    let mut source = None;
                    for index in 0..3 {
                        let rect = Rect::from_min_size(
                            strip.min + vec2(index as f32 * 100., 0.),
                            vec2(100., 28.),
                        );
                        let response =
                            ui.interact(rect, ui.id().with(index), egui::Sense::click_and_drag());
                        if response.dragged() || response.drag_stopped() {
                            source = Some(index);
                        }
                        let first = TabDragPreview::begin(ui);
                        tabs.paint(ui, rect, &response, index == 0, false, false);
                        preview.record(ui, rect, first);
                    }
                    preview.paint(ui, ui.id().with("preview"), source, strip);
                },
            )
        };
        let _ = frame(vec![Event::PointerMoved(start)]);
        let _ = frame(vec![button(start, true)]);
        for output in [
            frame(vec![Event::PointerMoved(end)]),
            frame(vec![button(end, false)]),
        ] {
            assert!(output.shapes.iter().any(|entry| {
                matches!(&entry.shape, Shape::Rect(rect)
                    if rect.rect.contains(end) && rect.fill.is_opaque() && entry.clip_rect == strip)
            }));
        }
        let settled = frame(vec![]);
        assert!(!settled
            .shapes
            .iter()
            .any(|entry| matches!(&entry.shape, Shape::Rect(rect) if rect.fill.is_opaque())));
    }
}

#[test]
fn the_open_outline_can_slide_horizontally_with_its_tab() {
    let ctx = egui::Context::default();
    simulate(&ctx, Effect::Mica, 80);
    let strip = Rect::from_min_size(pos2(10., 10.), vec2(300., 28.));
    let output = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.set_clip_rect(strip);
        let tabs = TabBackgrounds::panel(ui);
        let mut preview = TabDragPreview::default();
        for index in 0..2 {
            let rect =
                Rect::from_min_size(strip.min + vec2(index as f32 * 100., 0.), vec2(100., 28.));
            let response = ui.interact(rect, ui.id().with(index), egui::Sense::hover());
            let first = TabDragPreview::begin(ui);
            tabs.paint(ui, rect, &response, index == 1, false, false);
            preview.record(ui, rect, first);
        }
        preview.paint_at_gap(ui, ui.id().with("preview"), Some(0), strip, Some(2));
    });
    let (rect, clip) = output
        .shapes
        .iter()
        .find_map(|entry| match &entry.shape {
            Shape::Rect(rect) if rect.stroke.width > 0. => Some((rect.rect, entry.clip_rect)),
            _ => None,
        })
        .unwrap();
    assert!(rect.right() < strip.left() + 100.);
    assert!(clip.contains(rect.left_top()) && clip.contains(rect.right_top()));
    assert_eq!(clip.bottom(), strip.bottom());
}
