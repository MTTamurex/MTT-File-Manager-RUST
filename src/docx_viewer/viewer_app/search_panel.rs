use eframe::egui;

use super::DocxViewerApp;
use crate::document_viewer::{self, SearchAction};

impl DocxViewerApp {
    pub(super) fn show_search_panel(
        &mut self,
        ctx: &egui::Context,
        reading_area: egui::Rect,
        visible_match: Option<egui::Rect>,
    ) {
        if !self.search_active {
            return;
        }
        document_viewer::search_panel(
            ctx,
            "docx_search_panel",
            reading_area,
            visible_match,
            |ui| {
                let response = document_viewer::search_input(ui, &mut self.search_query);
                if response.changed() {
                    self.on_search_query_edited();
                }
                if self.search_input_focus_requested {
                    response.request_focus();
                    self.search_input_focus_requested = false;
                }
                self.search_input_has_focus = response.has_focus();
                self.search_action(document_viewer::search_input_action(ui, &response));
                document_viewer::search_status(
                    ui,
                    self.search_in_progress,
                    !self.last_searched_query.is_empty(),
                    self.current_match_idx,
                    self.search_results.len(),
                );
                self.search_action(document_viewer::search_actions(
                    ui,
                    !self.search_results.is_empty(),
                ));
                if self.scroll_to_match.is_some() {
                    ctx.request_repaint();
                }
            },
        );
    }

    fn search_action(&mut self, action: Option<SearchAction>) {
        match action {
            Some(SearchAction::Search) => self.execute_search(),
            Some(SearchAction::Previous) => self.previous_match(),
            Some(SearchAction::Next) => self.next_match(),
            Some(SearchAction::Close) => self.close_search(),
            None => {}
        }
    }
}
