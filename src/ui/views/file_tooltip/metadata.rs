//! Metadata area of the card: the location line and aligned property rows.

use crate::ui::components::settings_ui::{paint_icon, SettingsIcon};
use crate::ui::theme;
use eframe::egui::{self, RichText};

const TEXT_SIZE: f32 = 12.5;
const ICON_SIZE: f32 = 15.0;
const ICON_GAP: f32 = 8.0;
const ROW_HEIGHT: f32 = 22.0;
/// Smallest gap kept between a label and its value.
const VALUE_GAP: f32 = 12.0;
/// Label width kept visible when the value is very long.
const MIN_LABEL_WIDTH: f32 = 48.0;
/// Paths longer than this many characters are shortened in the middle, so
/// the drive and the innermost folders stay visible.
const MAX_PATH_CHARS: usize = 160;

/// Semantic icon in front of a metadata row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum MetaIcon {
    Modified,
    Created,
    Deleted,
}

impl MetaIcon {
    fn settings_icon(self) -> SettingsIcon {
        match self {
            Self::Modified => SettingsIcon::Clock,
            Self::Created => SettingsIcon::Calendar,
            Self::Deleted => SettingsIcon::Delete,
        }
    }
}

/// One property: optional icon, secondary label, right-aligned value.
#[derive(Hash)]
pub(crate) struct MetaRow {
    icon: Option<MetaIcon>,
    label: String,
    value: String,
}

impl MetaRow {
    /// `label` may be a translation ending in a colon; the card drops it.
    pub(crate) fn new(icon: Option<MetaIcon>, label: &str, value: String) -> Self {
        Self {
            icon,
            label: bare_label(label).to_string(),
            value,
        }
    }
}

/// Translated labels end in ":" (or "：" in CJK); the card's layout already
/// separates label and value.
fn bare_label(label: &str) -> &str {
    label.trim_end().trim_end_matches([':', '：']).trim_end()
}

/// Folder line: folder icon, then the path wrapped over as many lines as needed.
pub(super) fn location(ui: &mut egui::Ui, path: &str) {
    let colors = theme::settings_colors(ui.ctx());
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = ICON_GAP;
        leading_icon(ui, SettingsIcon::Folder, colors.secondary);
        let path = super::header::shorten_middle(path, MAX_PATH_CHARS);
        ui.add(
            egui::Label::new(
                RichText::new(path.as_ref())
                    .size(TEXT_SIZE)
                    .color(colors.text),
            )
            .wrap(),
        );
    });
    ui.add_space(4.0);
}

/// Paints one property row. The value is measured first and keeps its full
/// width; the label gets the space left and is cut with "…" when a long
/// translation does not fit.
pub(super) fn row(ui: &mut egui::Ui, row: &MetaRow) {
    let colors = theme::settings_colors(ui.ctx());
    let width = ui.available_width();
    let RowLayout {
        icon_space,
        label,
        value,
    } = layout_row(ui, row, width);

    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, ROW_HEIGHT), egui::Sense::hover());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Label,
            true,
            format!("{}: {}", row.label, row.value),
        )
    });
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    if let Some(icon) = row.icon {
        let center = egui::pos2(rect.left() + ICON_SIZE / 2.0, rect.center().y);
        paint_icon(
            painter,
            icon.settings_icon(),
            center,
            ICON_SIZE,
            colors.secondary,
        );
    }
    let label_pos = egui::pos2(
        rect.left() + icon_space,
        rect.center().y - label.size().y / 2.0,
    );
    let value_pos = egui::pos2(
        rect.right() - value.size().x,
        rect.center().y - value.size().y / 2.0,
    );
    painter.galley(label_pos, label, colors.secondary);
    painter.galley(value_pos, value, colors.text);
}

/// Measured text of one row.
struct RowLayout {
    /// Width taken by the leading icon and its gap.
    icon_space: f32,
    label: std::sync::Arc<egui::Galley>,
    value: std::sync::Arc<egui::Galley>,
}

fn layout_row(ui: &egui::Ui, row: &MetaRow, width: f32) -> RowLayout {
    let colors = theme::settings_colors(ui.ctx());
    let icon_space = if row.icon.is_some() {
        ICON_SIZE + ICON_GAP
    } else {
        0.0
    };
    let text_width = (width - icon_space).max(0.0);
    let value = truncated_galley(
        ui,
        &row.value,
        colors.text,
        (text_width - MIN_LABEL_WIDTH - VALUE_GAP).max(0.0),
    );
    let label = truncated_galley(
        ui,
        &row.label,
        colors.secondary,
        (text_width - value.size().x - VALUE_GAP).max(0.0),
    );
    RowLayout {
        icon_space,
        label,
        value,
    }
}

/// `text` laid out on one line, cut with "…" past `max_width`.
fn truncated_galley(
    ui: &egui::Ui,
    text: &str,
    color: egui::Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    egui::WidgetText::from(RichText::new(text).size(TEXT_SIZE).color(color)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_width,
        egui::TextStyle::Body,
    )
}

fn leading_icon(ui: &mut egui::Ui, icon: SettingsIcon, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ICON_SIZE, ROW_HEIGHT.min(ICON_SIZE + 4.0)),
        egui::Sense::hover(),
    );
    paint_icon(ui.painter(), icon, rect.center(), ICON_SIZE, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translated_labels_lose_their_trailing_colon() {
        assert_eq!(bare_label("Date modified:"), "Date modified");
        assert_eq!(bare_label("修改日期："), "修改日期");
        assert_eq!(bare_label("Size"), "Size");
    }

    /// Lays out `row` in a `width`-wide card column and returns
    /// (label cut, value cut, label end, value width).
    fn measure(row: &MetaRow, width: f32) -> (bool, bool, f32, f32) {
        let ctx = crate::ui::components::settings_ui::context_with_icon_font();
        let mut measured = None;
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            let layout = layout_row(ui, row, width);
            measured = Some((
                layout.label.elided,
                layout.value.elided,
                layout.icon_space + layout.label.size().x,
                layout.value.size().x,
            ));
        });
        measured.expect("one pass ran")
    }

    #[test]
    fn long_label_is_cut_before_the_value() {
        let row = MetaRow::new(
            Some(MetaIcon::Modified),
            "Ημερομηνία τροποποίησης:",
            "12 Δεκεμβρίου 2026 10:42".into(),
        );
        let (label_cut, value_cut, label_end, value_width) = measure(&row, 276.0);
        assert!(!value_cut);
        assert!(label_cut);
        assert!(label_end + VALUE_GAP + value_width <= 276.0 + 0.5);
    }

    #[test]
    fn short_row_keeps_both_texts_whole() {
        let row = MetaRow::new(
            Some(MetaIcon::Created),
            "Date created:",
            "2026-11-21 18:20".into(),
        );
        let (label_cut, value_cut, _, _) = measure(&row, 276.0);
        assert!(!label_cut);
        assert!(!value_cut);
    }
}
