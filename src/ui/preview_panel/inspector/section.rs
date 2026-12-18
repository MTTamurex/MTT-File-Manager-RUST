//! Blocks of the details panel below the header: titled sections separated by
//! a discrete rule, and label/value property rows in two columns.

use super::style::{self, BLOCK_GAP, BODY_SIZE, ROW_GAP, SECTION_ICON_SIZE, SECTION_TITLE_SIZE};
use crate::ui::components::settings_ui::{paint_icon, SettingsIcon};
use eframe::egui::{self, RichText};

/// Share of the width given to property names.
const LABEL_SHARE: f32 = 0.38;
const LABEL_MIN_WIDTH: f32 = 84.0;
const LABEL_MAX_WIDTH: f32 = 150.0;
const COLUMN_GAP: f32 = 10.0;

/// Lays out consecutive blocks: each one after the first starts with a rule.
#[derive(Default)]
pub(crate) struct Blocks {
    count: usize,
}

impl Blocks {
    /// Starts a block separated from the previous one by a rule.
    pub(crate) fn start(&mut self, ui: &mut egui::Ui) {
        if self.count > 0 {
            ui.add_space(BLOCK_GAP);
            style::divider(ui);
        }
        ui.add_space(BLOCK_GAP);
        self.count += 1;
    }

    /// Starts a block that belongs to the previous one (values summarising a
    /// preview): spacing only, no rule.
    pub(crate) fn start_attached(&mut self, ui: &mut egui::Ui) {
        ui.add_space(if self.count > 0 { BLOCK_GAP } else { 0.0 });
        self.count += 1;
    }

    /// Titled section of label/value rows; nothing is drawn when `rows` is empty.
    pub(crate) fn rows(
        &mut self,
        ui: &mut egui::Ui,
        icon: SettingsIcon,
        title: &str,
        rows: &[(String, String)],
    ) {
        if rows.is_empty() {
            return;
        }
        self.start(ui);
        title_row(ui, icon, title);
        property_rows(ui, rows);
    }
}

/// Icon and title of a section; `add_actions` places widgets on the right,
/// rightmost first.
pub(crate) fn title_row_with<R>(
    ui: &mut egui::Ui,
    icon: SettingsIcon,
    title: &str,
    add_actions: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let colors = style::colors(ui.ctx());
    let inner = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (rect, _) = ui.allocate_exact_size(
                egui::Vec2::splat(SECTION_ICON_SIZE + 2.0),
                egui::Sense::hover(),
            );
            paint_icon(
                ui.painter(),
                icon,
                rect.center(),
                SECTION_ICON_SIZE,
                colors.text,
            );
            ui.add(
                egui::Label::new(
                    RichText::new(title)
                        .size(SECTION_TITLE_SIZE)
                        .strong()
                        .color(colors.text),
                )
                .truncate(),
            );
            ui.with_layout(
                egui::Layout::right_to_left(egui::Align::Center),
                add_actions,
            )
            .inner
        })
        .inner;
    ui.add_space(style::TITLE_GAP);
    inner
}

pub(crate) fn title_row(ui: &mut egui::Ui, icon: SettingsIcon, title: &str) {
    title_row_with(ui, icon, title, |_| ());
}

pub(crate) fn property_rows(ui: &mut egui::Ui, rows: &[(String, String)]) {
    for (index, (label, value)) in rows.iter().enumerate() {
        if index > 0 {
            ui.add_space(ROW_GAP);
        }
        property(ui, label, |ui| {
            let color = style::colors(ui.ctx()).text;
            ui.add(egui::Label::new(RichText::new(value).size(BODY_SIZE).color(color)).wrap());
        });
    }
}

/// Property name on the left and the widgets of `add_value` on the right.
pub(crate) fn property<R>(
    ui: &mut egui::Ui,
    label: &str,
    add_value: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let secondary = style::colors(ui.ctx()).secondary;
    let label_width = label_width(ui.available_width());
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = COLUMN_GAP;
        ui.allocate_ui_with_layout(
            egui::vec2(label_width, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(label_width);
                ui.add(
                    egui::Label::new(RichText::new(label).size(BODY_SIZE).color(secondary)).wrap(),
                );
            },
        );
        ui.vertical(add_value).inner
    })
    .inner
}

fn label_width(available: f32) -> f32 {
    (available * LABEL_SHARE).clamp(LABEL_MIN_WIDTH, LABEL_MAX_WIDTH)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(add: impl FnMut(&mut egui::Ui)) {
        let ctx = crate::ui::components::settings_ui::context_with_icon_font();
        let mut add = add;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(300.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| add(ui),
        );
    }

    #[test]
    fn empty_sections_take_no_space() {
        run(|ui| {
            let top = ui.cursor().top();
            Blocks::default().rows(ui, SettingsIcon::Info, "General", &[]);
            assert_eq!(ui.cursor().top(), top);
        });
    }

    #[test]
    fn values_start_in_one_column_whatever_the_label_length() {
        let mut starts = Vec::new();
        run(|ui| {
            for label in ["Type", "A much longer property name"] {
                starts.push(property(ui, label, |ui| ui.label("value").rect.left()));
            }
        });
        assert!((starts[0] - starts[1]).abs() < 0.5, "{starts:?}");
    }

    #[test]
    fn label_column_scales_with_width_within_bounds() {
        assert_eq!(label_width(100.0), LABEL_MIN_WIDTH);
        assert_eq!(label_width(1000.0), LABEL_MAX_WIDTH);
        assert!((label_width(300.0) - 114.0).abs() < 0.01);
    }
}
