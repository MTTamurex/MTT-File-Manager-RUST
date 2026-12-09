//! Details tab: Property / Value table with group rows, as in Windows. Text
//! values and the star rating the file's handler can write are edited in place.
use super::widgets;
use crate::app::properties::model::{Load, WindowModel};
use crate::infrastructure::windows::file_properties::details::{DetailRow, FieldKind};
use eframe::egui;
use rust_i18n::t;

pub fn show(ui: &mut egui::Ui, model: &mut WindowModel) {
    let rows = match &model.details {
        Load::Ready(rows) => rows.clone(),
        Load::Failed(error) => return widgets::error(ui, error),
        Load::Idle | Load::Loading => return widgets::loading(ui),
    };
    let enabled = !model.applying;
    egui::Grid::new("properties_details")
        .num_columns(2)
        .spacing([16.0, 6.0])
        .min_col_width(widgets::LABEL_WIDTH)
        .striped(true)
        .show(ui, |ui| {
            ui.label(egui::RichText::new(t!("properties.property")).strong());
            ui.label(egui::RichText::new(t!("properties.value")).strong());
            ui.end_row();
            for detail in &rows {
                match detail {
                    DetailRow::Group(title) => {
                        // Grids allow no free spacing: an empty row parts the groups.
                        ui.label("");
                        ui.end_row();
                        ui.label(egui::RichText::new(title).strong());
                        ui.end_row();
                    }
                    DetailRow::Field(field) if field.kind == FieldKind::Stars => {
                        ui.label(&field.label);
                        let edit = model.edits.details.get_mut(&field.id);
                        let current = edit
                            .as_ref()
                            .map_or(field.value.as_str(), |(_, text)| text.as_str())
                            .parse()
                            .unwrap_or(0);
                        let editable = enabled && field.editable && edit.is_some();
                        if let (Some(count), Some((_, text))) =
                            (super::stars::show(ui, current, editable), edit)
                        {
                            *text = count.to_string();
                        }
                        ui.end_row();
                    }
                    DetailRow::Field(field) => {
                        ui.label(&field.label);
                        match model.edits.details.get_mut(&field.id) {
                            Some((_, text)) if field.editable => {
                                ui.add_enabled(
                                    enabled,
                                    egui::TextEdit::singleline(text)
                                        .frame(egui::Frame::NONE)
                                        .desired_width(f32::INFINITY)
                                        .hint_text(t!("properties.add_value")),
                                );
                            }
                            _ => {
                                ui.add(egui::Label::new(&field.value).wrap().selectable(true));
                            }
                        }
                        ui.end_row();
                    }
                }
            }
        });
}
