use super::TextViewerApp;
use crate::ui::theme;
use eframe::egui;

/// Room left of the line numbers.
const GUTTER_LEFT_PADDING: f32 = 8.0;
/// Room between the line numbers and the text, split by the gutter rule.
const GUTTER_GAP: f32 = 12.0;

impl TextViewerApp {
    pub(super) fn shows_formatted_markdown(&self) -> bool {
        self.is_markdown && !self.goto_open && self.scroll_to_line.is_none()
    }

    pub(super) fn show_content(&mut self, ui: &mut egui::Ui) {
        if self.shows_formatted_markdown() {
            self.show_markdown_content(ui);
            return;
        }

        let row_height = self.font_size + 4.0;
        let total_rows = self.total_lines;

        let scroll_id = egui::Id::new("text_viewer_content").with(&self.file_path);
        let mut scroll_area = egui::ScrollArea::both()
            .id_salt(scroll_id)
            .auto_shrink([false, false]);

        if let Some(target_line) = self.scroll_to_line.take() {
            let row_stride = row_height + ui.spacing().item_spacing.y;
            let y = target_line as f32 * row_stride;
            scroll_area = scroll_area.vertical_scroll_offset(y.max(0.0));
        }

        let colors = theme::settings_colors(ui.ctx());
        // Sized once from the line count, so the gutter never changes width
        // while scrolling.
        let digits = self.total_lines.max(1).to_string().len();
        let number_font = egui::FontId::monospace(self.font_size);
        let number_width = GUTTER_LEFT_PADDING
            + ui.painter()
                .layout_no_wrap("8".repeat(digits), number_font, colors.secondary)
                .size()
                .x;
        let item_spacing = ui.spacing().item_spacing.x;

        scroll_area.show_rows(ui, row_height, total_rows, |ui, row_range| {
            let separator_x =
                ui.max_rect().left() + number_width + (item_spacing + GUTTER_GAP) / 2.0;
            ui.painter().vline(
                separator_x,
                ui.clip_rect().y_range(),
                egui::Stroke::new(1.0, colors.card_border),
            );

            for line_idx in row_range {
                let line = self.line(line_idx);

                ui.horizontal(|ui| {
                    let line_num_text = format!("{:>digits$}", line_idx + 1);
                    ui.allocate_ui_with_layout(
                        egui::vec2(number_width, row_height),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            ui.label(
                                egui::RichText::new(&line_num_text)
                                    .monospace()
                                    .size(self.font_size)
                                    .color(colors.secondary),
                            );
                        },
                    );
                    ui.add_space(GUTTER_GAP);

                    self.show_searchable_line(ui, line_idx, line);
                });
            }
        });
    }
}
