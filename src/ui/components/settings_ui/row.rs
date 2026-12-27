//! One setting inside a card: icon, title, badges, short description,
//! always-visible warning, expandable details and a right-aligned control.

use super::badge::{badge, Badge};
use super::icon::{icon_tile, SettingsIcon};
use super::style::{
    CARD_PADDING_X, ICON_TILE_SIZE, ROW_DESCRIPTION_SIZE, ROW_PADDING_Y, ROW_TITLE_SIZE, SPACE_LG,
    SPACE_MD, SPACE_SM, SPACE_XS,
};
use crate::ui::theme;
use eframe::egui::{self, RichText};
use rust_i18n::t;

/// Space above the title and control so a one-line title is centred on the icon.
const TITLE_TOP_INSET: f32 = 8.0;
/// Vertical padding and title inset of rows in long lists (shortcuts).
const COMPACT_PADDING_Y: i8 = 6;
const COMPACT_TITLE_INSET: f32 = 4.0;

pub struct SettingRow<'a> {
    title: &'a str,
    icon: Option<SettingsIcon>,
    badges: Vec<Badge>,
    description: Option<&'a str>,
    warning: Option<&'a str>,
    details: Vec<&'a str>,
    enabled: bool,
    compact: bool,
    disabled_reason: Option<&'a str>,
}

impl<'a> SettingRow<'a> {
    pub fn new(title: &'a str) -> Self {
        Self {
            title,
            icon: None,
            badges: Vec::new(),
            description: None,
            warning: None,
            details: Vec::new(),
            enabled: true,
            disabled_reason: None,
            compact: false,
        }
    }

    pub fn icon(mut self, icon: SettingsIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn badge(mut self, badge: Badge) -> Self {
        self.badges.push(badge);
        self
    }

    pub fn description(mut self, text: &'a str) -> Self {
        self.description = Some(text);
        self
    }

    /// Caution that stays visible (data loss, irreversible actions).
    pub fn warning(mut self, text: &'a str) -> Self {
        self.warning = Some(text);
        self
    }

    /// Paragraph shown under "Learn more"; call again for more paragraphs.
    pub fn details(mut self, text: &'a str) -> Self {
        self.details.push(text);
        self
    }

    /// Disables the control; `reason` is shown while it is disabled.
    /// Tighter row for long lists of similar settings.
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn enabled(mut self, enabled: bool, reason: &'a str) -> Self {
        self.enabled = enabled;
        self.disabled_reason = Some(reason);
        self
    }

    /// Row with a switch. Returns true when toggled.
    pub fn toggle(self, ui: &mut egui::Ui, value: &mut bool) -> bool {
        let label = self.title;
        self.show(ui, |ui| super::toggle_switch(ui, value, label).changed())
    }

    /// Row with `control` on the right of the text. Widgets the control adds
    /// are placed right to left: the first one is the rightmost.
    pub fn show<R>(self, ui: &mut egui::Ui, control: impl FnOnce(&mut egui::Ui) -> R) -> R {
        let (control, ()) = self.layout(ui, Some(control), |_| ());
        control.expect("control was given")
    }

    /// Row with `control` on the right and `body` under the text (nested
    /// options, a chosen folder path).
    pub fn show_with_body<R, S>(
        self,
        ui: &mut egui::Ui,
        control: impl FnOnce(&mut egui::Ui) -> R,
        body: impl FnOnce(&mut egui::Ui) -> S,
    ) -> (R, S) {
        let (control, body) = self.layout(ui, Some(control), body);
        (control.expect("control was given"), body)
    }

    /// Row with a switch and `body` under the text; `body` gets the switch's
    /// new value (for options that only apply while it is on).
    pub fn toggle_with_body<S>(
        self,
        ui: &mut egui::Ui,
        value: &mut bool,
        body: impl FnOnce(&mut egui::Ui, bool) -> S,
    ) -> (bool, S) {
        let label = self.title;
        let current = std::cell::Cell::new(*value);
        let (changed, body) = self.show_with_body(
            ui,
            |ui| {
                let mut on = current.get();
                let changed = super::toggle_switch(ui, &mut on, label).changed();
                current.set(on);
                changed
            },
            |ui| body(ui, current.get()),
        );
        *value = current.get();
        (changed, body)
    }

    /// Row whose control is too large for the right side (option lists,
    /// segmented choices, tables): it goes under the text.
    pub fn stacked<S>(self, ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui) -> S) -> S {
        self.layout(ui, None::<fn(&mut egui::Ui)>, body).1
    }

    fn layout<R, S>(
        self,
        ui: &mut egui::Ui,
        control: Option<impl FnOnce(&mut egui::Ui) -> R>,
        body: impl FnOnce(&mut egui::Ui) -> S,
    ) -> (Option<R>, S) {
        let row = egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(CARD_PADDING_X, self.padding_y()))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    let control = control.map(|control| {
                        let inner = ui
                            .with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                                ui.add_space(self.title_inset());
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Min),
                                    |ui| ui.add_enabled_ui(self.enabled, control).inner,
                                )
                                .inner
                            })
                            .inner;
                        ui.add_space(SPACE_LG);
                        inner
                    });
                    let body = ui
                        .with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                            if let Some(icon) = self.icon {
                                ui.add_enabled_ui(self.enabled, |ui| icon_tile(ui, icon));
                                ui.add_space(SPACE_MD);
                            }
                            ui.vertical(|ui| self.text_column(ui, body)).inner
                        })
                        .inner;
                    (control, body)
                })
                .inner
            });
        super::reveal::mark(ui, self.title, row.response.rect);
        row.inner
    }

    fn padding_y(&self) -> i8 {
        if self.compact {
            COMPACT_PADDING_Y
        } else {
            ROW_PADDING_Y
        }
    }

    fn title_inset(&self) -> f32 {
        if self.compact {
            COMPACT_TITLE_INSET
        } else {
            TITLE_TOP_INSET
        }
    }

    fn text_column<S>(&self, ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui) -> S) -> S {
        let colors = theme::settings_colors(ui.ctx());
        ui.spacing_mut().item_spacing.y = SPACE_XS;
        if self.icon.is_some() {
            ui.set_min_height(ICON_TILE_SIZE);
        }
        ui.add_space(self.title_inset() - SPACE_XS);
        ui.add_enabled_ui(self.enabled, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = SPACE_SM;
                ui.label(
                    RichText::new(self.title)
                        .size(ROW_TITLE_SIZE)
                        .strong()
                        .color(colors.text),
                );
                for &kind in &self.badges {
                    badge(ui, kind);
                }
            });
            if let Some(description) = self.description {
                ui.label(
                    RichText::new(description)
                        .size(ROW_DESCRIPTION_SIZE)
                        .color(colors.secondary),
                );
            }
        });
        if let Some(warning) = self.warning {
            ui.label(
                RichText::new(warning)
                    .size(ROW_DESCRIPTION_SIZE)
                    .color(colors.warning),
            );
        }
        if let (false, Some(reason)) = (self.enabled, self.disabled_reason) {
            ui.label(
                RichText::new(reason)
                    .size(ROW_DESCRIPTION_SIZE)
                    .italics()
                    .color(colors.secondary),
            );
        }
        if !self.details.is_empty() {
            self.expandable_details(ui, &colors);
        }
        ui.add_enabled_ui(self.enabled, body).inner
    }

    fn expandable_details(&self, ui: &mut egui::Ui, colors: &theme::SettingsColors) {
        let id = ui.make_persistent_id(("setting_details", self.title));
        let mut state =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
        let openness = state.openness(ui.ctx());
        if learn_more_link(ui, state.is_open(), openness, colors.accent).clicked() {
            state.toggle(ui);
        }
        state.show_body_unindented(ui, |ui| {
            ui.add_space(SPACE_XS);
            for paragraph in &self.details {
                ui.label(
                    RichText::new(*paragraph)
                        .size(ROW_DESCRIPTION_SIZE)
                        .color(colors.secondary),
                );
            }
        });
    }
}

/// "Learn more" / "Show less" link with a chevron that turns as it opens.
fn learn_more_link(
    ui: &mut egui::Ui,
    open: bool,
    openness: f32,
    color: egui::Color32,
) -> egui::Response {
    let label = if open {
        t!("settings.show_less")
    } else {
        t!("settings.learn_more")
    };
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(ROW_DESCRIPTION_SIZE),
        color,
    );
    let chevron_width = 10.0;
    let size = egui::vec2(
        galley.size().x + SPACE_XS + chevron_width,
        galley.size().y + 2.0,
    );
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let text_pos = egui::pos2(rect.min.x, rect.center().y - galley.size().y / 2.0);
        let text_width = galley.size().x;
        painter.galley(text_pos, galley, color);
        if response.hovered() {
            let y = rect.center().y + ROW_DESCRIPTION_SIZE / 2.0 + 1.0;
            painter.hline(rect.min.x..=rect.min.x + text_width, y, (1.0, color));
        }
        let center = egui::pos2(rect.max.x - chevron_width / 2.0, rect.center().y);
        let rotation = egui::emath::Rot2::from_angle(openness * std::f32::consts::PI);
        let points = [
            egui::vec2(-3.5, -1.75),
            egui::vec2(0.0, 1.75),
            egui::vec2(3.5, -1.75),
        ]
        .map(|offset| center + rotation * offset);
        painter.line(points.to_vec(), (1.4, color));
        if response.has_focus() {
            super::paint_focus_outline(ui, rect.expand(2.0), 4.0);
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label.to_string())
    });
    response
}

/// Secondary note under a control inside a row body.
pub fn hint(ui: &mut egui::Ui, text: &str) {
    let color = theme::settings_colors(ui.ctx()).secondary;
    let label = ui.label(RichText::new(text).size(ROW_DESCRIPTION_SIZE).color(color));
    super::reveal::mark(ui, text, label.rect.expand(3.0));
}

/// Caution inside a row body.
pub fn warning_hint(ui: &mut egui::Ui, text: &str) {
    let color = theme::settings_colors(ui.ctx()).warning;
    ui.label(RichText::new(text).size(ROW_DESCRIPTION_SIZE).color(color));
}
