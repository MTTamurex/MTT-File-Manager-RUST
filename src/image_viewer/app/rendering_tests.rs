use super::*;

#[test]
fn header_background_reaches_the_canvas_on_first_frame_and_font_change() {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let mut app = crate::image_viewer::app::tests::test_app("folder/image.png".into());
    for size in [14.0, 20.0] {
        let mut canvas_top = 0.0;
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.style_mut()
                .text_styles
                .insert(egui::TextStyle::Body, egui::FontId::proportional(size));
            app.render_header(ui);
            canvas_top = ui.available_rect_before_wrap().top();
        });
        let painted_bottom = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.rect.width() >= ctx.viewport_rect().width() => {
                    Some(rect.rect.intersect(shape.clip_rect).bottom())
                }
                _ => None,
            })
            .reduce(f32::max)
            .expect("header background");
        assert!(
            (painted_bottom - canvas_top).abs() < 0.1,
            "{painted_bottom} vs {canvas_top}"
        );
    }
}

#[test]
fn image_only_senses_drag_when_it_can_pan() {
    assert!(!image_interaction_sense(false).senses_drag());
    assert!(image_interaction_sense(false).senses_click());
    assert!(image_interaction_sense(true).senses_drag());
    assert!(image_interaction_sense(true).senses_click());
}

#[test]
fn zoom_consumes_wheel_delta() {
    let ctx = egui::Context::default();
    let consumed = std::cell::Cell::new(0.0);
    let remaining = std::cell::Cell::new(egui::Vec2::ZERO);
    let mut input = egui::RawInput::default();
    input.events.push(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(12.0, 30.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    });

    let _ = ctx.run_ui(input, |ui| {
        consumed.set(take_zoom_wheel_delta(ui));
        remaining.set(ui.input(|i| i.smooth_scroll_delta()));
    });

    assert!(consumed.get().abs() > f32::EPSILON);
    assert_eq!(remaining.get(), egui::Vec2::ZERO);
}
