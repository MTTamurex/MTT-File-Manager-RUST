//! Type scale, spacing and the small shared controls of the analyzer window.
//! Colours always come from the active theme (`theme::settings_colors`), the
//! same source the settings window and the details panel use.

use crate::ui::components::settings_ui::{self, paint_icon, SettingsIcon};
use crate::ui::theme::{self, SettingsColors};
use eframe::egui::{self, Color32, Sense, Stroke, StrokeKind};
use std::sync::Arc;

// Type scale.
pub(super) const TITLE_SIZE: f32 = 17.0;
pub(super) const SECTION_TITLE_SIZE: f32 = 13.0;
pub(super) const BODY_SIZE: f32 = 13.0;
pub(super) const CAPTION_SIZE: f32 = 12.0;
pub(super) const HERO_SIZE: f32 = 26.0;
pub(super) const HERO_UNIT_SIZE: f32 = 15.0;

// Controls: the treemap toolbar matches the segmented metric selector; the
// results panel bars use the compact height.
pub(super) const CONTROL_HEIGHT: f32 = settings_ui::SEGMENTED_CHOICE_HEIGHT;
pub(super) const COMPACT_HEIGHT: f32 = 32.0;
pub(super) const CONTROL_RADIUS: f32 = 6.0;
pub(super) const ICON_SIZE: f32 = 16.0;
const BUTTON_PAD_X: f32 = 12.0;
const BUTTON_GAP: f32 = 7.0;
const BADGE_RADIUS: f32 = 3.5;

pub(super) fn colors(ctx: &egui::Context) -> SettingsColors {
    theme::settings_colors(ctx)
}

/// Thin horizontal rule in the theme's separator colour.
pub(super) fn hline(painter: &egui::Painter, x: egui::Rangef, y: f32, ctx: &egui::Context) {
    painter.hline(x, y, Stroke::new(1.0, colors(ctx).separator));
}

/// Rounded capacity bar in the drive-usage colours chosen in Appearance,
/// including their low-space thresholds.
pub(super) fn usage_bar(painter: &egui::Painter, rect: egui::Rect, fraction: f32) {
    let ctx = painter.ctx();
    let radius = rect.height() / 2.0;
    painter.rect_filled(rect, radius, theme::drive_usage_background_color(ctx));
    if fraction > 0.0 {
        let filled = egui::Rect::from_min_size(
            rect.min,
            egui::vec2(
                (rect.width() * fraction.clamp(0.0, 1.0)).max(rect.height()),
                rect.height(),
            ),
        );
        painter.rect_filled(filled, radius, theme::drive_usage_color(ctx, fraction));
    }
}

/// Single-line galley that ends in "…" when wider than `max_width`.
pub(super) fn elided(
    painter: &egui::Painter,
    text: &str,
    font: egui::FontId,
    color: Color32,
    max_width: f32,
) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, max_width.max(1.0));
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    painter.layout_job(job)
}

/// Icon of the active icon pack in a `size`-point square allocated inline.
pub(super) fn inline_icon(ui: &mut egui::Ui, icon: SettingsIcon, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), Sense::hover());
    if ui.is_rect_visible(rect) {
        paint_icon(ui.painter(), icon, rect.center(), size, color);
    }
}

/// Title of a sidebar or panel section, optionally led by an icon.
pub(super) fn section_title(ui: &mut egui::Ui, icon: Option<SettingsIcon>, text: &str) {
    let colors = colors(ui.ctx());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if let Some(icon) = icon {
            inline_icon(ui, icon, ICON_SIZE, colors.secondary);
        }
        ui.label(
            egui::RichText::new(text)
                .size(SECTION_TITLE_SIZE)
                .strong()
                .color(colors.text),
        );
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Bordered button on the control surface (Rescan, Filters, Cancel).
    Outlined,
    /// Accent-filled main action of a region (Find duplicates).
    Primary,
    Destructive,
}

/// Button of the analyzer's toolbars: optional icon followed by a label, at
/// the shared control height.
#[must_use = "call `show` to add the button"]
pub(super) struct ActionButton<'a> {
    label: &'a str,
    icon: Option<SettingsIcon>,
    tooltip: Option<&'a str>,
    kind: Kind,
    enabled: bool,
    /// `Some` for an on/off mode (reported as such to screen readers).
    selected: Option<bool>,
    badge: bool,
    height: f32,
    max_width: f32,
}

impl<'a> ActionButton<'a> {
    pub(super) fn new(label: &'a str) -> Self {
        Self {
            label,
            icon: None,
            tooltip: None,
            kind: Kind::Outlined,
            enabled: true,
            selected: None,
            badge: false,
            height: CONTROL_HEIGHT,
            max_width: f32::INFINITY,
        }
    }

    /// Height of the results panel bars instead of the treemap toolbar.
    pub(super) fn compact(mut self) -> Self {
        self.height = COMPACT_HEIGHT;
        self
    }

    pub(super) fn icon(mut self, icon: SettingsIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub(super) fn tooltip(mut self, tooltip: &'a str) -> Self {
        self.tooltip = Some(tooltip);
        self
    }

    pub(super) fn primary(mut self) -> Self {
        self.kind = Kind::Primary;
        self
    }

    pub(super) fn destructive(mut self) -> Self {
        self.kind = Kind::Destructive;
        self
    }

    /// Wrap long localized actions inside a narrow comparison column.
    pub(super) fn max_width(mut self, width: f32) -> Self {
        self.max_width = width;
        self
    }

    pub(super) fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Marks an open/active mode with the accent selection surface.
    pub(super) fn selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self
    }

    /// Small accent dot in the corner, e.g. while filters are in effect.
    pub(super) fn badge(mut self, badge: bool) -> Self {
        self.badge = badge;
        self
    }

    fn padding(&self) -> f32 {
        BUTTON_PAD_X * 2.0 + self.icon.map_or(0.0, |_| ICON_SIZE + BUTTON_GAP)
    }

    fn galley(&self, ui: &egui::Ui) -> Arc<egui::Galley> {
        ui.painter().layout(
            self.label.to_owned(),
            egui::FontId::proportional(BODY_SIZE),
            Color32::PLACEHOLDER,
            (self.max_width - self.padding()).max(1.0),
        )
    }

    pub(super) fn width(&self, ui: &egui::Ui) -> f32 {
        self.padding() + self.galley(ui).size().x
    }

    pub(super) fn show(self, ui: &mut egui::Ui) -> egui::Response {
        self.show_inner(ui, None)
    }

    /// Match another button's width, wrapping the label when necessary.
    pub(super) fn show_at_width(self, ui: &mut egui::Ui, width: f32) -> egui::Response {
        self.max_width(width).show_inner(ui, Some(width))
    }

    fn show_inner(self, ui: &mut egui::Ui, width: Option<f32>) -> egui::Response {
        let colors = colors(ui.ctx());
        let galley = self.galley(ui);
        let width = width.unwrap_or_else(|| self.padding() + galley.size().x);
        let height = self.height.max(galley.size().y + 8.0);
        let sense = if self.enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, mut response) = ui.allocate_exact_size(egui::vec2(width, height), sense);
        if self.enabled {
            response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        if let Some(tooltip) = self.tooltip {
            response = response.on_hover_text(tooltip);
        }
        if ui.is_rect_visible(rect) {
            self.paint(ui, rect, &response, galley, &colors);
        }
        let (enabled, selected, label) = (self.enabled, self.selected, self.label);
        response.widget_info(|| match selected {
            Some(selected) => {
                egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, selected, label)
            }
            None => egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label),
        });
        response
    }

    fn paint(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        response: &egui::Response,
        galley: Arc<egui::Galley>,
        colors: &SettingsColors,
    ) {
        let painter = ui.painter();
        let hovered = self.enabled && response.hovered();
        let pressed = self.enabled && response.is_pointer_button_down_on();
        let (fill, stroke, content) = match self.kind {
            Kind::Primary => {
                let fill = if !self.enabled {
                    colors.accent.gamma_multiply(0.45)
                } else if pressed {
                    colors.accent.gamma_multiply(0.85)
                } else if hovered {
                    colors.accent.gamma_multiply(0.92)
                } else {
                    colors.accent
                };
                (fill, Stroke::NONE, theme::accent_text_color(ui.ctx()))
            }
            Kind::Outlined if self.selected == Some(true) => (
                settings_ui::accent_tint(ui.ctx()),
                Stroke::new(1.0, colors.accent),
                colors.text,
            ),
            Kind::Destructive if self.enabled => {
                let active = pressed || hovered;
                let ink = super::mix(colors.error, colors.text, 0.36);
                let fill = super::mix(colors.card, colors.error, if active { 0.16 } else { 0.08 });
                let border = super::mix(colors.card_border, ink, if active { 0.8 } else { 0.45 });
                (fill, Stroke::new(1.0, border), ink)
            }
            Kind::Outlined | Kind::Destructive => {
                let fill = if pressed || hovered {
                    colors.control_hover
                } else {
                    colors.control
                };
                let text = if self.enabled {
                    colors.text
                } else {
                    colors.secondary.gamma_multiply(0.6)
                };
                (fill, Stroke::new(1.0, colors.card_border), text)
            }
        };
        painter.rect(rect, CONTROL_RADIUS, fill, stroke, StrokeKind::Inside);

        let mut x = rect.left() + BUTTON_PAD_X;
        if let Some(icon) = self.icon {
            let icon_color = if self.selected == Some(true) && self.kind == Kind::Outlined {
                colors.accent
            } else {
                content
            };
            let center = egui::pos2(x + ICON_SIZE / 2.0, rect.center().y);
            paint_icon(painter, icon, center, ICON_SIZE, icon_color);
            x += ICON_SIZE + BUTTON_GAP;
        }
        let text_pos = egui::pos2(x, rect.center().y - galley.size().y / 2.0);
        painter.galley(text_pos, galley, content);

        if self.badge {
            let center = rect.right_top() + egui::vec2(-BADGE_RADIUS - 3.0, BADGE_RADIUS + 3.0);
            painter.circle_filled(center, BADGE_RADIUS, colors.accent);
        }
        if response.has_focus() {
            settings_ui::paint_focus_outline(ui, rect, CONTROL_RADIUS);
        }
    }
}

/// Combo boxes and text fields of the results panel bars: compact height,
/// theme control fills, a visible border and the shared corner radius.
pub(super) fn use_compact_controls(ui: &mut egui::Ui) {
    let colors = colors(ui.ctx());
    settings_ui::use_card_control_colors(ui, &colors);
    settings_ui::use_text_field_colors(ui);
    ui.spacing_mut().interact_size.y = COMPACT_HEIGHT;
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.inactive.bg_stroke = Stroke::new(1.0, colors.card_border);
    for widget in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        widget.corner_radius = (CONTROL_RADIUS as u8).into();
    }
}

/// Large figure with its unit set smaller ("664.13" + "GB").
pub(super) fn hero_figure(ui: &mut egui::Ui, value: &str) {
    let colors = colors(ui.ctx());
    let (number, unit) = match value.rsplit_once(' ') {
        Some((number, unit)) if number.starts_with(|c: char| c.is_ascii_digit()) => {
            (number, Some(unit))
        }
        _ => (value, None),
    };
    let mut job = egui::text::LayoutJob::default();
    let format = |size: f32| egui::TextFormat {
        font_id: egui::FontId::proportional(size),
        color: colors.text,
        valign: egui::Align::BOTTOM,
        ..Default::default()
    };
    job.append(number, 0.0, format(HERO_SIZE));
    if let Some(unit) = unit {
        job.append(unit, 5.0, format(HERO_UNIT_SIZE));
    }
    ui.label(job);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(add: impl FnMut(&mut egui::Ui)) {
        let ctx = settings_ui::context_with_icon_font();
        let mut add = add;
        let _ = ctx.run_ui(Default::default(), |ui| add(ui));
    }

    #[test]
    fn buttons_share_the_control_height_and_grow_with_their_label() {
        let (mut short, mut long, mut with_icon) = (egui::Vec2::ZERO, egui::Vec2::ZERO, 0.0);
        run(|ui| {
            short = ActionButton::new("Go").show(ui).rect.size();
            long = ActionButton::new("Find duplicates").show(ui).rect.size();
            with_icon = ActionButton::new("Go")
                .icon(SettingsIcon::Search)
                .show(ui)
                .rect
                .width();
        });
        assert_eq!(short.y, CONTROL_HEIGHT);
        assert_eq!(long.y, CONTROL_HEIGHT);
        assert!(long.x > short.x);
        assert!(with_icon > short.x);
    }

    #[test]
    fn disabled_buttons_take_no_clicks() {
        let mut sense = Sense::click();
        run(|ui| {
            sense = ActionButton::new("Find duplicates")
                .primary()
                .enabled(false)
                .show(ui)
                .sense;
        });
        assert!(!sense.senses_click());
    }
}
