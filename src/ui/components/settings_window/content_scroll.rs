use crate::ui::components::settings_ui::reveal;
use eframe::egui;

const CONTROL_SCROLLBAR_GAP: f32 = 8.0;

/// Keep the floating appearance while reserving room for its expanded width.
pub(super) fn show<R>(
    ui: &mut egui::Ui,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::scroll_area::ScrollAreaOutput<R> {
    show_with_selection(ui, |ui| (add_contents(ui), None))
}

/// The search field keeps keyboard focus while arrows select a result. Expose
/// that selection through the body scroll as well as the inner list scroll.
pub(super) fn show_with_selection<R>(
    ui: &mut egui::Ui,
    add_contents: impl FnOnce(&mut egui::Ui) -> (R, Option<egui::Rect>),
) -> egui::scroll_area::ScrollAreaOutput<R> {
    ui.scope(|ui| {
        let scroll = &mut ui.spacing_mut().scroll;
        scroll.floating = true;
        scroll.floating_allocated_width = scroll.bar_width + CONTROL_SCROLLBAR_GAP;
        let body_size = ui.clip_rect().size();
        let mut focus = None;
        let output = egui::ScrollArea::vertical()
            .id_salt("settings_window_content")
            .wheel_scroll_multiplier(super::WHEEL_SCROLL_MULTIPLIER)
            .auto_shrink([false, false])
            .animated(false)
            .show_viewport(ui, |ui, viewport| {
                let (result, selection) = add_contents(ui);
                if let Some(mut rect) = reveal::highlight(ui) {
                    // Keep the heading visible even for rows taller than the viewport.
                    let align = if rect.height() > viewport.height() {
                        egui::Align::Min
                    } else {
                        egui::Align::Center
                    };
                    ui.scroll_to_rect(rect, Some(align));
                    rect.max = rect.min + rect.size().min(body_size);
                    focus = Some((rect, viewport.top()));
                } else if let Some(rect) =
                    selection.or_else(|| super::body_scroll::clipped_focus_target(ui, body_size))
                {
                    ui.scroll_to_rect(rect, None);
                    focus = Some((rect, viewport.top()));
                }
                result
            });
        // The inner scroll area consumes both axes. Let the body reveal what
        // remains clipped after the page has scrolled, including the right edge.
        if let Some((rect, old_offset)) = focus {
            let rect = rect.translate(egui::vec2(0.0, old_offset - output.state.offset.y));
            ui.scroll_to_rect(rect, None);
        }
        output
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::super::body_scroll;
    use super::*;
    use crate::ui::components::settings_ui;

    #[test]
    fn vertical_wheel_step_is_scaled_once_by_the_page_or_the_body() {
        for (height, page_offset, body_offset) in [(800.0, 6.0, 0.0), (40.0, 0.0, 6.0)] {
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                events: vec![
                    egui::Event::PointerMoved(egui::pos2(80.0, 80.0)),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        phase: egui::TouchPhase::Move,
                        delta: egui::vec2(0.0, -4.0),
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                ui.set_max_size(egui::vec2(360.0, 240.0));
                let body = body_scroll::show(ui, |ui| show(ui, |ui| ui.add_space(height)));
                assert_eq!(body.inner.state.offset.y, page_offset);
                assert_eq!(body.state.offset.y, body_offset);
            });
        }
    }

    #[test]
    fn scrollbar_reserves_space_for_controls_at_different_widths_and_scales() {
        for width in [320.0, 640.0] {
            for pixels_per_point in [1.0, 2.0] {
                for bar_width in [10.0, 18.0] {
                    let ctx = egui::Context::default();
                    ctx.set_pixels_per_point(pixels_per_point);
                    ctx.global_style_mut(|style| {
                        style.animation_time = 0.0;
                        style.spacing.scroll.bar_width = bar_width;
                    });
                    let scrollbar_hover = std::cell::Cell::new(egui::Pos2::ZERO);
                    for frame in 0..3 {
                        let _ = ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO, egui::vec2(width + 32.0, 240.0))),
                                time: Some(frame as f64),
                                events: vec![egui::Event::PointerMoved(scrollbar_hover.get())],
                                ..Default::default()
                            },
                            |ui| {
                                ui.set_max_size(egui::vec2(width, 180.0));
                                let outer = ui.available_rect_before_wrap();
                                scrollbar_hover.set(egui::pos2(outer.right() - 1.0, outer.center().y));
                                let original_scroll = ui.spacing().scroll;
                                let output = show(ui, |ui| {
                                    let mut expected_scroll = original_scroll;
                                    expected_scroll.floating = true;
                                    expected_scroll.floating_allocated_width = bar_width + CONTROL_SCROLLBAR_GAP;
                                    assert_eq!(ui.spacing().scroll, expected_scroll,
                                        "keep the original floating scrollbar appearance and opacity settings");
                                    let mut enabled = true;
                                    settings_ui::toggle_row(ui, "Option", &mut enabled);
                                    let toggle_right = ui.min_rect().right();
                                    let button = ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| ui.button("Action"),
                                    ).inner.rect;
                                    // Match full-width groups used by settings pages.
                                    ui.group(|ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label("Description");
                                    });
                                    ui.add_space(600.0);
                                    (toggle_right, button.right())
                                });
                                assert_eq!(ui.spacing().scroll, original_scroll);
                                if frame > 0 {
                                    let scrollbar_left = outer.right() - bar_width;
                                    for control_right in [output.inner.0, output.inner.1] {
                                        assert!(scrollbar_left - control_right >= CONTROL_SCROLLBAR_GAP - 0.1,
                                            "controls must remain outside the scrollbar's reserved lane");
                                    }
                                    assert!(output.content_size.y > output.inner_rect.height());
                                }
                            },
                        );
                    }
                }
            }
        }
    }
}
