//! Building blocks shared by the Properties tabs: label/value grids in the
//! Windows property sheet arrangement, drawn in the app theme.
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

pub const LABEL_WIDTH: f32 = 110.0;
pub const BUTTON_SIZE: egui::Vec2 = egui::vec2(88.0, 26.0);

/// Label/value rows aligned on one column, as in the Windows sheets.
pub fn grid(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([10.0, 10.0])
        .min_col_width(LABEL_WIDTH)
        .show(ui, add);
}

pub fn row(ui: &mut egui::Ui, name: &str, value: &str) {
    ui.label(name);
    ui.add(egui::Label::new(value).wrap().selectable(true));
    ui.end_row();
}

pub fn separator(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
}

pub fn button(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    ui.add_enabled(enabled, egui::Button::new(text).min_size(BUTTON_SIZE))
        .clicked()
}

/// A checkbox that shows "mixed" (`None`); clicking a mixed box ticks it.
pub fn tri_checkbox(ui: &mut egui::Ui, value: &mut Option<bool>, text: &str) -> bool {
    let mut checked = value.unwrap_or(false);
    let response = ui.add(egui::Checkbox::new(&mut checked, text).indeterminate(value.is_none()));
    if response.changed() {
        *value = Some(value.is_none() || checked);
    }
    response.changed()
}

pub fn secondary(ui: &mut egui::Ui, text: &str) {
    ui.add(
        egui::Label::new(egui::RichText::new(text).color(theme::secondary_text_color(ui.ctx())))
            .wrap(),
    );
}

pub fn error(ui: &mut egui::Ui, text: &str) {
    ui.add(
        egui::Label::new(egui::RichText::new(text).color(theme::DRIVE_USAGE_CRITICAL_COLOR)).wrap(),
    );
}

pub fn loading(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.spinner();
        secondary(ui, &t!("file_info.metadata_loading"));
    });
}

pub fn contents_text(files: u64, folders: u64) -> String {
    t!(
        "properties.contents_value",
        files = bytes_text(files),
        folders = bytes_text(folders)
    )
    .to_string()
}

/// "1.23 GB (1,234,567,890 bytes)".
pub fn size_text(bytes: u64) -> String {
    let formatted = crate::infrastructure::windows::formatting::format_size(bytes);
    t!(
        "properties.size_value",
        size = formatted,
        bytes = bytes_text(bytes)
    )
    .to_string()
}

/// "1,234,567,890" with the language's thousands separator.
pub fn bytes_text(value: u64) -> String {
    group_digits(value, &t!("properties.thousands_separator"))
}

pub fn group_digits(value: u64, separator: &str) -> String {
    let digits = value.to_string();
    let mut grouped = String::with_capacity(digits.len() * 2);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push_str(separator);
        }
        grouped.push(digit);
    }
    grouped
}

pub fn date_text(ticks: u64) -> String {
    crate::infrastructure::windows::formatting::format_filetime_with_format(
        ticks,
        crate::domain::date_format::date_format(),
    )
}

#[cfg(test)]
mod tests {
    use super::group_digits;

    #[test]
    fn digits_are_grouped_by_thousands() {
        assert_eq!(group_digits(0, ","), "0");
        assert_eq!(group_digits(999, ","), "999");
        assert_eq!(group_digits(1_000, "."), "1.000");
        assert_eq!(group_digits(53_248, ","), "53,248");
        assert_eq!(group_digits(1_234_567_890, " "), "1 234 567 890");
    }
}
