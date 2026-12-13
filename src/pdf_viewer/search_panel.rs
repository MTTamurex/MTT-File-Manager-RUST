//! Floating search panel at the top right of the reading area. It overlays the
//! pages, so opening or closing it never changes their layout, and it takes
//! pointer input only inside its own frame.

use eframe::egui;
use rust_i18n::t;

use super::toolbar::group_separator;
use super::viewer_app::PdfViewerApp;
use crate::ui::components::settings_ui::{SettingsIcon, ToolButton};
use crate::ui::theme;

const PANEL_MARGIN: f32 = 10.0;
const QUERY_WIDTH: f32 = 200.0;
const STATUS_PADDING: f32 = 6.0;

impl PdfViewerApp {
    pub(super) fn show_search_panel(&mut self, ctx: &egui::Context, reading_area: egui::Rect) {
        if !self.search_active {
            return;
        }
        let colors = theme::settings_colors(ctx);
        let frame = egui::Frame::new()
            .fill(colors.card)
            .stroke(egui::Stroke::new(1.0, colors.card_border))
            .corner_radius(8)
            .inner_margin(egui::Margin::same(6))
            .shadow(egui::Shadow {
                offset: [0, 2],
                blur: 8,
                spread: 0,
                color: egui::Color32::from_black_alpha(40),
            });
        egui::Area::new(egui::Id::new("pdf_search_panel"))
            .constrain_to(reading_area.shrink(PANEL_MARGIN))
            .anchor(egui::Align2::RIGHT_TOP, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                frame.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        self.search_panel_contents(ui);
                    });
                });
            });
    }

    fn search_panel_contents(&mut self, ui: &mut egui::Ui) {
        let response = ui.add(
            egui::TextEdit::singleline(&mut self.search_query)
                .hint_text(t!("pdfviewer.search_placeholder").to_string())
                .desired_width(QUERY_WIDTH),
        );
        self.search_input_has_focus = response.has_focus();
        if response.changed() {
            self.on_search_query_edited();
        }
        if self.search_input_focus_requested {
            response.request_focus();
            self.search_input_focus_requested = false;
        }

        let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter));
        if enter_pressed && (response.has_focus() || response.lost_focus()) {
            if ui.input(|i| i.modifiers.shift) {
                self.prev_match();
            } else {
                self.execute_search();
            }
        }

        self.search_status(ui);

        if ToolButton::new(SettingsIcon::Search, &t!("pdfviewer.search_button"))
            .show(ui)
            .clicked()
        {
            self.execute_search();
        }
        group_separator(ui);

        let has_results = !self.search_results.is_empty();
        if ToolButton::new(SettingsIcon::ChevronLeft, &t!("pdfviewer.search_prev"))
            .enabled(has_results)
            .show(ui)
            .clicked()
        {
            self.prev_match();
        }
        if ToolButton::new(SettingsIcon::ChevronRight, &t!("pdfviewer.search_next"))
            .enabled(has_results)
            .show(ui)
            .clicked()
        {
            self.next_match();
        }
        if ToolButton::new(SettingsIcon::Close, &t!("pdfviewer.search_close"))
            .show(ui)
            .clicked()
        {
            self.close_search();
        }
    }

    /// Progress, "no matches" or the match position, from the search state
    /// already kept; nothing while no search has run.
    fn search_status(&self, ui: &mut egui::Ui) {
        let colors = theme::settings_colors(ui.ctx());
        let (text, color) = if self.search_in_progress {
            (t!("pdfviewer.search_searching"), colors.secondary)
        } else if !self.search_results.is_empty() {
            (
                t!(
                    "pdfviewer.search_result_count",
                    current = self.current_match_idx + 1,
                    total = self.search_results.len()
                ),
                colors.secondary,
            )
        } else if !self.last_searched_query.is_empty() {
            (t!("pdfviewer.search_no_results"), colors.error)
        } else {
            return;
        };
        ui.add_space(STATUS_PADDING);
        ui.add(egui::Label::new(egui::RichText::new(text).color(color)).selectable(false));
        ui.add_space(STATUS_PADDING);
    }
}
