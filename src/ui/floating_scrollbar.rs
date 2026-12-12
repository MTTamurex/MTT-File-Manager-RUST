//! The app's scroll bar for views that scroll themselves: thin while resting,
//! wider under the pointer, shown only while the pointer is over the view, and
//! tinted from the theme's text color with the opacities of the global
//! `ScrollStyle` (see `theme::apply_scroll_style`).
use eframe::egui::{self, Color32, Rect, Sense, Ui};

const RESTING_WIDTH: f32 = 3.0;
const HOVER_WIDTH: f32 = 8.0;
const MARGIN: f32 = 2.0;
const MIN_HANDLE: f32 = 30.0;

/// Width at the right edge of the viewport that the bar can cover.
pub(crate) const LANE_WIDTH: f32 = HOVER_WIDTH + 2.0 * MARGIN;

/// Paints the bar at the right edge of `viewport` and applies track clicks
/// and handle drags to `offset`. Does nothing when the content fits.
#[allow(clippy::too_many_arguments)]
pub(crate) fn show(
    ui: &mut Ui,
    id: egui::Id,
    viewport: Rect,
    content_height: f32,
    max_scroll: f32,
    current_scroll: f32,
    offset: &mut f32,
) {
    let viewport_height = viewport.height();
    if viewport_height <= 0.0 || content_height <= viewport_height || max_scroll <= 0.0 {
        return;
    }

    // A wide interaction zone makes the thin bar easy to grab.
    let interact_rect = Rect::from_min_max(
        egui::pos2(viewport.right() - LANE_WIDTH, viewport.top()),
        viewport.right_bottom(),
    );
    let response = ui.interact(interact_rect, id, Sense::click_and_drag());
    let hovered = response.hovered() || response.dragged();
    let pointer_in_viewport = ui.input(|input| {
        input
            .pointer
            .hover_pos()
            .is_some_and(|position| viewport.contains(position))
    });
    let width = if hovered { HOVER_WIDTH } else { RESTING_WIDTH };
    let bar = Rect::from_min_max(
        egui::pos2(viewport.right() - width - MARGIN, viewport.top()),
        egui::pos2(viewport.right() - MARGIN, viewport.bottom()),
    );

    let handle_height = (viewport_height / content_height * viewport_height)
        .max(MIN_HANDLE)
        .min(viewport_height.max(MIN_HANDLE));
    let travel = (viewport_height - handle_height).max(1.0);
    let handle = Rect::from_min_size(
        egui::pos2(
            bar.left(),
            viewport.top() + current_scroll / max_scroll * travel,
        ),
        egui::vec2(width, handle_height),
    );

    if response.clicked() {
        if let Some(position) = ui.input(|input| input.pointer.interact_pos()) {
            let handle_top = position.y - bar.top() - handle_height / 2.0;
            *offset = (handle_top / travel * max_scroll).clamp(0.0, max_scroll);
        }
    } else if response.dragged() {
        *offset = (*offset + response.drag_delta().y * max_scroll / travel).clamp(0.0, max_scroll);
    }

    let style = &ui.style().spacing.scroll;
    let background_opacity = if hovered {
        style.interact_background_opacity
    } else {
        style.dormant_background_opacity
    };
    if background_opacity > 0.0 {
        ui.painter().rect_filled(
            bar,
            4.0,
            Color32::from_black_alpha((background_opacity * 255.0) as u8),
        );
    }
    let target_opacity = if hovered {
        style.interact_handle_opacity
    } else if pointer_in_viewport {
        style.active_handle_opacity
    } else {
        style.dormant_handle_opacity
    };

    // Fade between states instead of switching abruptly.
    let dt = ui.input(|input| input.predicted_dt).min(0.05);
    let opacity = ui.ctx().data_mut(|data| {
        let current = data.get_temp_mut_or_insert_with::<f32>(id.with("opacity"), || 0.0);
        let speed = if target_opacity > *current { 12.0 } else { 6.0 };
        *current += (target_opacity - *current) * (dt * speed).min(1.0);
        if (*current - target_opacity).abs() < 0.01 {
            *current = target_opacity;
        }
        *current
    });
    if opacity > 0.005 {
        let base = ui.visuals().widgets.inactive.fg_stroke.color;
        let color =
            Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), (opacity * 255.0) as u8);
        ui.painter().rect_filled(handle, width / 2.0, color);
    }
    if (opacity - target_opacity).abs() > 0.01 {
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, pointer: Option<egui::Pos2>) -> Vec<egui::Rect> {
        let viewport = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 100.0));
        let events = pointer
            .map(|position| vec![egui::Event::PointerMoved(position)])
            .unwrap_or_default();
        let output = ctx.run_ui(
            egui::RawInput {
                events,
                predicted_dt: 1.0,
                ..Default::default()
            },
            |ui| {
                let mut offset = 0.0;
                show(
                    ui,
                    egui::Id::new("bar"),
                    viewport,
                    400.0,
                    300.0,
                    0.0,
                    &mut offset,
                );
            },
        );
        output
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Rect(rect) => Some(rect.rect),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn handle_is_hidden_until_the_pointer_enters_the_view() {
        let ctx = egui::Context::default();
        crate::ui::theme::apply_scroll_style(&ctx);
        assert!(frame(&ctx, None).is_empty());
        let shown = frame(&ctx, Some(egui::pos2(50.0, 50.0)));
        assert_eq!(shown.len(), 1);
        assert!((shown[0].width() - RESTING_WIDTH).abs() < 0.01);
    }
}
