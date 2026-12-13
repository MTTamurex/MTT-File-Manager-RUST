//! Floating search panel at the top right of the reading area. It overlays the
//! text, so opening or closing it never moves the lines, and it takes pointer
//! input only inside its own frame.

use eframe::egui;
use rust_i18n::t;

use super::super::toolbar::{floating_panel_frame, group_separator};
use super::TextViewerApp;
use crate::ui::components::settings_ui::{SettingsIcon, ToolButton};
use crate::ui::theme;

const PANEL_MARGIN: f32 = 10.0;
const QUERY_WIDTH: f32 = 200.0;
const STATUS_PADDING: f32 = 6.0;

impl TextViewerApp {
    pub(in super::super) fn show_search_panel(
        &mut self,
        ctx: &egui::Context,
        reading_area: egui::Rect,
    ) {
        if !self.search.open {
            return;
        }
        let frame = floating_panel_frame(ctx);
        egui::Area::new(egui::Id::new("text_search_panel"))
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
            egui::TextEdit::singleline(&mut self.search.query)
                .desired_width(QUERY_WIDTH)
                .hint_text(t!("textviewer.search_placeholder").to_string()),
        );
        if self.search.focus_request {
            response.request_focus();
            self.search.focus_request = false;
        }

        if response.changed() && self.search.query.trim() != self.search.submitted_query {
            self.search.clear_results();
            self.scroll_to_line = None;
        }

        let enter_pressed = ui.input(|input| input.key_pressed(egui::Key::Enter));
        if enter_pressed && (response.has_focus() || response.lost_focus()) {
            if ui.input(|input| input.modifiers.shift) {
                self.previous_search_match();
            } else {
                self.execute_search();
            }
        }

        self.search_status(ui);

        if ToolButton::new(SettingsIcon::Search, &t!("textviewer.search_button"))
            .show(ui)
            .clicked()
        {
            self.execute_search();
        }
        group_separator(ui);

        let has_results = self.search.occurrences.len() > 0;
        if ToolButton::new(SettingsIcon::ChevronLeft, &t!("textviewer.search_prev"))
            .enabled(has_results)
            .show(ui)
            .clicked()
        {
            self.previous_search_match();
        }
        if ToolButton::new(SettingsIcon::ChevronRight, &t!("textviewer.search_next"))
            .enabled(has_results)
            .show(ui)
            .clicked()
        {
            self.next_search_match();
        }
        if ToolButton::new(SettingsIcon::Close, &t!("textviewer.search_close"))
            .show(ui)
            .clicked()
        {
            self.close_search();
        }
    }

    /// "No matches" or the match position, from the results already kept;
    /// nothing while no search has run.
    fn search_status(&self, ui: &mut egui::Ui) {
        let colors = theme::settings_colors(ui.ctx());
        let (text, color) = if self.search.submitted_query.is_empty() {
            return;
        } else if self.search.occurrences.len() > 0 {
            (
                t!(
                    "textviewer.search_result_count",
                    current = (self.search.current + 1).to_string(),
                    total = self.search.occurrences.len().to_string()
                ),
                colors.secondary,
            )
        } else {
            (t!("textviewer.search_no_results"), colors.error)
        };
        ui.add_space(STATUS_PADDING);
        ui.add(egui::Label::new(egui::RichText::new(text).color(color)).selectable(false));
        ui.add_space(STATUS_PADDING);
    }
}
