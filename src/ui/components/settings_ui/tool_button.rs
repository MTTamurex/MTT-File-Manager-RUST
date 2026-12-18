//! Compact toolbar actions: an icon, optionally followed by a short label (or
//! a short label alone),
//! on a surface that only appears while hovered, pressed or selected.

use super::icon::{paint_icon, SettingsIcon};
use crate::ui::theme;
use eframe::egui::{self, Color32, Rect, Sense, Stroke, StrokeKind};

const HEIGHT: f32 = 28.0;
const ICON_SIZE: f32 = 18.0;
const RADIUS: f32 = 6.0;
const LABEL_LEFT_PAD: f32 = 7.0;
const LABEL_GAP: f32 = 6.0;
const LABEL_RIGHT_PAD: f32 = 9.0;
const TEXT_PAD: f32 = 8.0;
const SEPARATOR_HEIGHT: f32 = 18.0;
const DOUBLED_ICON_SCALE: f32 = 0.85;
/// Shift of each copy of a doubled icon, as a fraction of its size.
const DOUBLED_ICON_OFFSET: f32 = 0.2;

/// A toolbar action; `tooltip` is also its accessible name.
#[must_use = "call `show` to add the button"]
pub struct ToolButton<'a> {
    icon: Option<SettingsIcon>,
    tooltip: &'a str,
    label: Option<&'a str>,
    enabled: bool,
    selected: bool,
    destructive: bool,
    doubled: bool,
}

impl<'a> ToolButton<'a> {
    pub(crate) const ICON_BUTTON_WIDTH: f32 = HEIGHT;

    pub(crate) fn text_button_width(text_width: f32) -> f32 {
        (text_width + 2.0 * TEXT_PAD).max(HEIGHT)
    }

    pub fn new(icon: SettingsIcon, tooltip: &'a str) -> Self {
        Self {
            icon: Some(icon),
            tooltip,
            label: None,
            enabled: true,
            selected: false,
            destructive: false,
            doubled: false,
        }
    }

    /// A button that shows only `label`, for actions named by a symbol such as "1:1".
    pub fn text(label: &'a str, tooltip: &'a str) -> Self {
        Self {
            icon: None,
            label: Some(label),
            ..Self::new(SettingsIcon::Image, tooltip)
        }
    }

    /// Text drawn after the icon, for actions an icon alone does not explain.
    pub fn label(mut self, label: &'a str) -> Self {
        self.label = Some(label);
        self
    }

    /// A disabled button still shows its tooltip but takes no clicks or focus.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Marks an active mode (not a one-shot action) with the selection surface.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Tints the icon with the error colour while hovered, for actions such as delete.
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    /// Draws the icon twice side by side, e.g. a double chevron for "first" or "last".
    pub fn doubled(mut self) -> Self {
        self.doubled = true;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> egui::Response {
        let colors = theme::settings_colors(ui.ctx());
        let font = egui::TextStyle::Body.resolve(ui.style());
        let galley = self.label.map(|label| {
            ui.painter()
                .layout_no_wrap(label.to_owned(), font, colors.text)
        });
        let width = match (&galley, self.icon) {
            (None, _) => HEIGHT,
            (Some(galley), None) => Self::text_button_width(galley.size().x),
            (Some(galley), Some(_)) => {
                LABEL_LEFT_PAD + ICON_SIZE + LABEL_GAP + galley.size().x + LABEL_RIGHT_PAD
            }
        };
        let sense = if self.enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width, HEIGHT), sense);
        // Toolbars can sit next to the docked video player.
        crate::ui::video_overlay::hover_text(&response, self.tooltip);
        let mut response = response;
        if self.enabled {
            response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        }

        if ui.is_rect_visible(rect) {
            self.paint(ui, rect, &response, galley);
        }

        let (enabled, selected, tooltip) = (self.enabled, self.selected, self.tooltip);
        response.widget_info(|| {
            if selected {
                egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, true, tooltip)
            } else {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, tooltip)
            }
        });
        response
    }

    fn paint(
        &self,
        ui: &egui::Ui,
        rect: Rect,
        response: &egui::Response,
        galley: Option<std::sync::Arc<egui::Galley>>,
    ) {
        let colors = theme::settings_colors(ui.ctx());
        let painter = ui.painter();
        let hovered = self.enabled && response.hovered();
        let pressed = self.enabled && response.is_pointer_button_down_on();

        if self.selected {
            painter.rect(
                rect,
                RADIUS,
                super::accent_tint(ui.ctx()),
                Stroke::new(1.0, colors.accent),
                StrokeKind::Inside,
            );
        } else if pressed {
            painter.rect_filled(rect, RADIUS, colors.control_hover);
        } else if hovered {
            painter.rect_filled(rect, RADIUS, colors.control);
        }

        let text_color = if self.enabled {
            colors.text
        } else {
            disabled(colors.secondary)
        };
        let icon_color = if !self.enabled {
            text_color
        } else if self.selected {
            colors.accent
        } else if self.destructive && hovered {
            colors.error
        } else {
            colors.text
        };

        match (galley, self.icon) {
            (Some(galley), Some(icon)) => {
                let icon_center = egui::pos2(
                    rect.left() + LABEL_LEFT_PAD + ICON_SIZE / 2.0,
                    rect.center().y,
                );
                paint_icon(painter, icon, icon_center, ICON_SIZE, icon_color);
                let text_pos = egui::pos2(
                    icon_center.x + ICON_SIZE / 2.0 + LABEL_GAP,
                    rect.center().y - galley.size().y / 2.0,
                );
                painter.galley(text_pos, galley, text_color);
            }
            (Some(galley), None) => {
                let color = if self.selected {
                    colors.accent
                } else {
                    text_color
                };
                let text_pos = rect.center() - galley.size() / 2.0;
                painter.galley(text_pos, galley, color);
            }
            (None, Some(icon)) if self.doubled => {
                let size = ICON_SIZE * DOUBLED_ICON_SCALE;
                let offset = egui::vec2(size * DOUBLED_ICON_OFFSET, 0.0);
                paint_icon(painter, icon, rect.center() - offset, size, icon_color);
                paint_icon(painter, icon, rect.center() + offset, size, icon_color);
            }
            (None, Some(icon)) => paint_icon(painter, icon, rect.center(), ICON_SIZE, icon_color),
            (None, None) => {}
        }

        if response.has_focus() && !self.selected {
            super::paint_focus_outline(ui, rect, RADIUS);
        }
    }
}

fn disabled(color: Color32) -> Color32 {
    color.gamma_multiply(0.5)
}

/// Thin vertical rule between groups of toolbar actions.
pub fn tool_separator(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(1.0, SEPARATOR_HEIGHT), Sense::hover());
    let color = theme::settings_colors(ui.ctx()).card_border;
    ui.painter()
        .vline(rect.center().x, rect.y_range(), Stroke::new(1.0, color));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(add: impl FnMut(&mut egui::Ui)) -> egui::Context {
        let ctx = super::super::context_with_icon_font();
        let mut add = add;
        let _ = ctx.run_ui(Default::default(), |ui| add(ui));
        ctx
    }

    #[test]
    fn icon_only_button_is_square() {
        let mut size = egui::Vec2::ZERO;
        run(|ui| {
            size = ToolButton::new(SettingsIcon::Copy, "Copy")
                .show(ui)
                .rect
                .size()
        });
        assert_eq!(size, egui::Vec2::splat(HEIGHT));
    }

    #[test]
    fn label_widens_the_button_but_keeps_its_height() {
        let mut size = egui::Vec2::ZERO;
        run(|ui| {
            size = ToolButton::new(SettingsIcon::Crop, "Crop")
                .label("Crop")
                .show(ui)
                .rect
                .size();
        });
        assert!(size.x > HEIGHT);
        assert_eq!(size.y, HEIGHT);
    }

    #[test]
    fn text_button_is_never_narrower_than_an_icon_button() {
        let mut size = egui::Vec2::ZERO;
        run(|ui| size = ToolButton::text("1", "One").show(ui).rect.size());
        assert!(size.x >= HEIGHT);
        assert_eq!(size.y, HEIGHT);
    }

    #[test]
    fn disabled_button_does_not_take_clicks() {
        let mut sense = Sense::click();
        run(|ui| {
            sense = ToolButton::new(SettingsIcon::Delete, "Delete")
                .enabled(false)
                .show(ui)
                .sense;
        });
        assert!(!sense.senses_click());
    }
}
