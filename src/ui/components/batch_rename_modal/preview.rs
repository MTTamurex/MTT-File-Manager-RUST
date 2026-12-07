use crate::app::batch_rename::{BatchRenameState, PreviewRow};
use crate::ui::theme;
use eframe::egui::{self, Color32, RichText};
use rust_i18n::t;

pub(super) fn render(
    ui: &mut egui::Ui,
    state: &mut BatchRenameState,
    preview: &[PreviewRow],
    height: f32,
) -> bool {
    let mut changed = false;
    egui::ScrollArea::vertical()
        .id_salt("batch_preview_scroll")
        .max_height(height)
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            egui::Grid::new("batch_preview_grid")
                .num_columns(3)
                .striped(true)
                .spacing([8.0, 2.0])
                .show(ui, |ui| {
                    let text = theme::text_color(ui.ctx());
                    for label in [
                        t!("batch_rename.col_num"),
                        t!("batch_rename.col_original"),
                        t!("batch_rename.col_new"),
                    ] {
                        ui.label(RichText::new(label).strong().color(text));
                    }
                    ui.end_row();
                    for (i, row) in preview.iter().enumerate() {
                        ui.weak(format!("{}.", i + 1));
                        ui.colored_label(text, &row.old_name);
                        let error_color = Color32::from_rgb(220, 80, 80);
                        if state.edit_individually {
                            let mut name = state
                                .individual_names
                                .get(&row.source)
                                .unwrap_or(&row.new_name)
                                .clone();
                            let normalized = name != row.new_name;
                            let editor = egui::TextEdit::singleline(&mut name)
                                .id(ui.id().with(&row.source))
                                .desired_width(f32::INFINITY)
                                .text_color(if row.conflict { error_color } else { text });
                            let response = if normalized {
                                ui.vertical(|ui| {
                                    let response = ui.add(editor);
                                    ui.label(&row.new_name);
                                    response
                                })
                                .inner
                            } else {
                                ui.add(editor)
                            };
                            if response.changed() {
                                state.individual_names.insert(row.source.clone(), name);
                                changed = true;
                            }
                        } else if row.conflict {
                            ui.colored_label(
                                error_color,
                                format!("{}{}", row.new_name, t!("batch_rename.conflict_suffix")),
                            );
                        } else {
                            ui.colored_label(text, &row.new_name);
                        }
                        ui.end_row();
                    }
                });
        });
    changed
}
