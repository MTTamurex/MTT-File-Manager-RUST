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
        .min_scrolled_height(height)
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            let name_width = ((ui.available_width() - NUMBER_WIDTH - 2.0 * COLUMN_GAP) / 2.0)
                .floor()
                .max(0.0);
            let row_height = FILE_ROW_HEIGHT.max(ui.text_style_height(&egui::TextStyle::Body));
            let name_size = [name_width, row_height];
            ui.spacing_mut().item_spacing.x = COLUMN_GAP;
            let text = theme::text_color(ui.ctx());
            ui.horizontal(|ui| {
                for (label, width) in [
                    (t!("batch_rename.col_num"), NUMBER_WIDTH),
                    (t!("batch_rename.col_original"), name_width),
                    (t!("batch_rename.col_new"), name_width),
                ] {
                    ui.add_sized(
                        [width, row_height],
                        filename_label(RichText::new(label).strong().color(text)),
                    );
                }
            });
            for (i, row) in preview.iter().enumerate() {
                let stripe = (i % 2 == 0).then(|| ui.painter().add(egui::Shape::Noop));
                let response = ui.push_id(&row.source, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [NUMBER_WIDTH, row_height],
                            filename_label(RichText::new(format!("{}.", i + 1)).weak()),
                        );
                        ui.add_sized(
                            name_size,
                            filename_label(RichText::new(&row.old_name).color(text)),
                        );
                        let error_color = Color32::from_rgb(220, 80, 80);
                        if state.edit_individually {
                            let mut name = state
                                .individual_names
                                .get(&row.source)
                                .unwrap_or(&row.new_name)
                                .clone();
                            let normalized = name != row.new_name;
                            let editor = egui::TextEdit::singleline(&mut name)
                                .id(ui.id().with("new_name"))
                                .desired_width(name_width)
                                .text_color(if row.conflict { error_color } else { text });
                            let response = if normalized {
                                ui.vertical(|ui| {
                                    let response = ui.add_sized(name_size, editor);
                                    ui.add_sized(name_size, filename_label(&row.new_name));
                                    response
                                })
                                .inner
                            } else {
                                ui.add_sized(name_size, editor)
                            };
                            if response.changed() {
                                state.individual_names.insert(row.source.clone(), name);
                                changed = true;
                            }
                        } else if row.conflict {
                            ui.add_sized(
                                name_size,
                                filename_label(
                                    RichText::new(format!(
                                        "{}{}",
                                        row.new_name,
                                        t!("batch_rename.conflict_suffix")
                                    ))
                                    .color(error_color),
                                ),
                            );
                        } else {
                            ui.add_sized(
                                name_size,
                                filename_label(RichText::new(&row.new_name).color(text)),
                            );
                        }
                    })
                    .response
                    .rect
                });
                if let Some(stripe) = stripe {
                    ui.painter().set(
                        stripe,
                        egui::Shape::rect_filled(response.inner, 0.0, ui.visuals().faint_bg_color),
                    );
                }
            }
        });
    changed
}
use super::layout::{filename_label, COLUMN_GAP, FILE_ROW_HEIGHT, NUMBER_WIDTH};
