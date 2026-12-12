use crate::ui::theme;
use eframe::egui;

/// Space between the window edge and its content.
pub(super) const PADDING_X: f32 = 16.0;
pub(super) const HEADER_HEIGHT: f32 = 46.0;
pub(super) const SEARCH_HEIGHT: f32 = 38.0;
pub(super) const CATEGORY_HEIGHT: f32 = 30.0;
pub(super) const TOOLBAR_HEIGHT: f32 = 34.0;
pub(super) const FOOTER_HEIGHT: f32 = 28.0;
pub(super) const CONTROL_HEIGHT: f32 = 28.0;
pub(super) const CONTROL_RADIUS: f32 = 6.0;
pub(super) const WINDOW_RADIUS: u8 = 12;
/// The advanced filter side panel.
pub(super) const PANEL_WIDTH: f32 = 208.0;
/// Narrower than this, results take the whole width and the panel stays hidden.
pub(super) const MIN_RESULTS_WIDTH: f32 = 420.0;

/// The window keeps a fixed size relative to the main window: wide enough for
/// the filter panel beside the results, never larger than the main window.
pub(super) fn modal_size(viewport: egui::Rect) -> egui::Vec2 {
    let room = (viewport.size() - egui::Vec2::splat(32.0)).max(egui::Vec2::splat(1.0));
    egui::vec2(
        (viewport.width() * 0.62).clamp(720.0, 1100.0),
        (viewport.height() * 0.80).clamp(460.0, 860.0),
    )
    .min(room)
}

/// Splits the body into the filter panel (when shown and there is room) and
/// the results area.
/// Whether a body this wide has room for the panel beside usable results.
pub(super) fn panel_fits(body_width: f32) -> bool {
    body_width - PANEL_WIDTH >= MIN_RESULTS_WIDTH
}

pub(super) fn body_columns(
    body: egui::Rect,
    panel_visible: bool,
) -> (Option<egui::Rect>, egui::Rect) {
    if !panel_visible || !panel_fits(body.width()) {
        return (None, body);
    }
    let panel = egui::Rect::from_min_size(body.min, egui::vec2(PANEL_WIDTH, body.height()));
    let results = egui::Rect::from_min_max(egui::pos2(panel.right() + 1.0, body.top()), body.max);
    (Some(panel), results)
}

/// A full-width rule between the window's sections.
pub(super) fn divider(ui: &mut egui::Ui) {
    let color = theme::settings_colors(ui.ctx()).card_border;
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        egui::Stroke::new(1.0, color),
    );
}

pub(super) fn centered_modal_area(viewport: egui::Rect) -> egui::Area {
    // Anchor using the measured size: translated filters can exceed the preferred width.
    egui::Area::new(super::modal_layer_id().id)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .constrain_to(viewport)
        .order(egui::Order::Foreground)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_is_dropped_before_results_get_too_narrow() {
        let body = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 500.0));
        let (panel, results) = body_columns(body, true);
        assert_eq!(panel.map(|rect| rect.width()), Some(PANEL_WIDTH));
        assert!(results.width() >= MIN_RESULTS_WIDTH);
        assert_eq!(body_columns(body, false), (None, body));
        let narrow = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 500.0));
        assert_eq!(body_columns(narrow, true), (None, narrow));
    }

    #[test]
    fn modal_fits_small_main_windows() {
        let small = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 420.0));
        let size = modal_size(small);
        assert!(size.x <= 608.0 && size.y <= 388.0);
    }

    #[test]
    fn modal_stays_centered_when_content_exceeds_preferred_width() {
        let ctx = egui::Context::default();
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
        for width in [640.0, 950.0] {
            let mut actual = egui::Rect::NOTHING;
            // Area sizing is measured on the first pass and positioned on the next.
            for _ in 0..3 {
                let _ = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(viewport),
                        ..Default::default()
                    },
                    |ui| {
                        actual = centered_modal_area(viewport)
                            .show(ui.ctx(), |ui| {
                                ui.allocate_exact_size(
                                    egui::vec2(width, 600.0),
                                    egui::Sense::hover(),
                                );
                            })
                            .response
                            .rect;
                    },
                );
            }
            assert!((actual.width() - width).abs() < 1.0);
            assert!((actual.center().x - viewport.center().x).abs() < 1.0);
            assert!((actual.center().y - viewport.center().y).abs() < 1.0);
        }
    }
}
