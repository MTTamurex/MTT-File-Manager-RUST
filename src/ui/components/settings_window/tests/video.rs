use super::*;
use crate::app::settings_window_geometry::SettingsWindowGeometry;
use crate::ui::{svg_icons::SvgIconManager, video_overlay};
use egui::{pos2, vec2, Event, Rect, Shape};

#[test]
fn dragging_settings_clips_only_the_painted_window_until_it_closes() {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let mut icons = SvgIconManager::new();
    let video = Rect::from_min_max(pos2(1300., 220.), pos2(1550., 370.));
    let mut saved = None;
    let mut draw = |events, open: bool, layout_video: bool| {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1600., 960.))),
            predicted_dt: 0.25,
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(2.0);
        let mut cuts = Vec::new();
        let output = ctx.run_ui(input, |ui| {
            video_overlay::begin_frame(&ctx);
            let pending = open.then(|| disable_background(ui));
            if open {
                render_settings_backdrop(&ctx);
            }
            if layout_video {
                video_overlay::set_video_rect(ui, video);
            }
            let mut overlay = None;
            if let Some(input) = pending {
                input.restore(&ctx);
                // A reserved paint slot before the frame defeats first-shape detection.
                ctx.layer_painter(geometry::window_layer()).add(Shape::Noop);
                let frame = window_frame(&ctx, &theme::settings_colors(&ctx));
                let response = geometry::window(&ctx, saved)
                    .frame(frame)
                    .show(&ctx, |ui| {
                        let mut keep_open = true;
                        render_settings_title_bar(ui, &mut icons, true, &mut keep_open);
                        show_body(ui, keep_open, |_| {});
                        overlay = WindowOverlay::from_body(ui, frame, frame.fill);
                    })
                    .unwrap();
                saved = SettingsWindowGeometry::from_rect(response.response.rect);
            }
            cuts = video_overlay::current_rects(&ctx, overlay, None);
        });
        let painted = output.shapes.iter().find_map(|entry| match &entry.shape {
            Shape::Vec(parts) => match parts.as_slice() {
                [Shape::Rect(_), Shape::Rect(frame)] if frame.fill.a() > 0 => Some(frame.rect),
                _ => None,
            },
            _ => None,
        });
        let expected = painted.filter(|rect| rect.intersect(video).is_positive());
        assert_eq!(cuts.len(), usize::from(expected.is_some()));
        if let Some(rect) = expected {
            assert_eq!(cuts[0].rect, rect);
            assert_eq!(cuts[0].corner_radius, WINDOW_RADIUS);
            assert!(cuts[0].round_to_pixels);
        }
        painted
    };

    for _ in 0..3 {
        draw(vec![], true, true);
    }
    let initial = draw(vec![], true, true).unwrap();
    assert!(initial.right() < video.left());
    let start = initial.center_top() + vec2(0., 24.);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    draw(vec![Event::PointerMoved(start)], true, true);
    draw(vec![button(start, true)], true, true);
    let partial = start + vec2(160., 0.);
    let moved = draw(vec![Event::PointerMoved(partial)], true, true).unwrap();
    assert!(video.x_range().contains(moved.right()));
    let full = start + vec2(320., 0.);
    let moved = draw(vec![Event::PointerMoved(full)], true, true).unwrap();
    assert!(moved.contains_rect(video));
    draw(vec![button(full, false)], true, false);
    draw(vec![], true, true);
    assert!(draw(vec![], false, true).is_none());
}
