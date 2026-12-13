use eframe::egui;
use rust_i18n::t;

use super::super::renderer::XlsxSearchMatch;
use super::rendering::search_match_rect;
use super::XlsxViewerApp;
use crate::document_viewer::{self, SearchAction};

impl XlsxViewerApp {
    pub(super) fn toggle_search(&mut self) {
        if self.search_active {
            self.close_search();
        } else {
            self.search_active = true;
            self.search_input_focus_requested = true;
        }
    }

    fn close_search(&mut self) {
        self.search_active = false;
        self.search_input_has_focus = false;
        self.search_generation = self.search_generation.wrapping_add(1);
        self.search_in_progress = false;
        self.search_results.clear();
        self.search_query.clear();
        self.current_match_idx = 0;
        self.last_searched_query.clear();
        self.pending_search_navigation = None;
    }

    fn execute_search(&mut self) {
        let query = self.search_query.trim().to_owned();
        if query.is_empty() {
            self.search_generation = self.search_generation.wrapping_add(1);
            self.search_in_progress = false;
            self.search_results.clear();
            self.current_match_idx = 0;
            self.last_searched_query.clear();
            return;
        }
        if query == self.last_searched_query
            && (self.search_in_progress || !self.search_results.is_empty())
        {
            return;
        }

        self.search_generation = self.search_generation.wrapping_add(1);
        self.search_in_progress = self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.request_search(self.search_generation, query.clone()));
        self.last_searched_query = query;
        self.search_results.clear();
        self.current_match_idx = 0;
    }

    pub(super) fn accept_search_result(
        &mut self,
        generation: u64,
        query: String,
        matches: Vec<XlsxSearchMatch>,
    ) {
        if !self.search_active
            || generation != self.search_generation
            || query != self.last_searched_query
            || query != self.search_query.trim()
        {
            return;
        }

        self.search_in_progress = false;
        self.search_results = matches;
        self.current_match_idx = 0;
        if !self.search_results.is_empty() {
            self.go_to_match(0);
        }
    }

    fn next_match(&mut self) {
        if self.search_results.is_empty() {
            return;
        }
        self.go_to_match((self.current_match_idx + 1) % self.search_results.len());
    }

    fn previous_match(&mut self) {
        if self.search_results.is_empty() {
            return;
        }
        let previous = if self.current_match_idx == 0 {
            self.search_results.len() - 1
        } else {
            self.current_match_idx - 1
        };
        self.go_to_match(previous);
    }

    fn go_to_match(&mut self, index: usize) {
        let Some(search_match) = self.search_results.get(index).cloned() else {
            return;
        };
        if self.select_sheet_for_search(&search_match) {
            self.current_match_idx = index;
        }
    }

    pub(super) fn handle_search_shortcuts(&mut self, ctx: &egui::Context) {
        let toggle = ctx.input_mut(|input| {
            if input.modifiers.ctrl && !input.modifiers.shift && input.key_pressed(egui::Key::F) {
                if let Some(position) = input.events.iter().position(|event| {
                    matches!(
                        event,
                        egui::Event::Key {
                            key: egui::Key::F,
                            ..
                        }
                    )
                }) {
                    input.events.remove(position);
                }
                true
            } else {
                false
            }
        });
        if toggle {
            self.toggle_search();
        }

        if self.search_active
            && ctx.input_mut(|input| {
                if input.key_pressed(egui::Key::Escape) {
                    if let Some(position) = input.events.iter().position(|event| {
                        matches!(
                            event,
                            egui::Event::Key {
                                key: egui::Key::Escape,
                                ..
                            }
                        )
                    }) {
                        input.events.remove(position);
                    }
                    true
                } else {
                    false
                }
            })
        {
            self.close_search();
            return;
        }

        if self.search_active
            && ctx.input(|input| input.key_pressed(egui::Key::F3) && !input.modifiers.ctrl)
        {
            if ctx.input(|input| input.modifiers.shift) {
                self.previous_match();
            } else {
                self.next_match();
            }
        }
    }

    pub(super) fn show_search_panel(&mut self, ctx: &egui::Context, reading_area: egui::Rect) {
        if !self.search_active {
            return;
        }

        let width = (reading_area.width() - 34.0).clamp(1.0, 326.0);
        let visible_match = self.latest_render_key.and_then(|key| {
            let current = self.search_results.get(self.current_match_idx)?;
            if current.sheet_index != key.sheet_index {
                return None;
            }
            search_match_rect(current, key, ctx.pixels_per_point().max(0.5))
                .map(|rect| rect.translate(reading_area.min.to_vec2()))
        });
        document_viewer::search_panel(
            ctx,
            "xlsx_search_panel",
            reading_area,
            visible_match,
            |ui| {
                ui.vertical(|ui| {
                    ui.set_width(width);
                    // One row normally; at narrow widths keep the entire field above the actions.
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let actions_width =
                            document_viewer::search_actions_width(ui.spacing().item_spacing.x);
                        let inline_input_width = width - actions_width;
                        let min_input_width =
                            (ui.text_style_height(&egui::TextStyle::Body) * 4.0).max(64.0);
                        let input_width = if inline_input_width >= min_input_width {
                            inline_input_width
                        } else {
                            width
                        };
                        let response = document_viewer::search_input_with_hint(
                            ui,
                            &mut self.search_query,
                            &t!("xlsxviewer.search_placeholder"),
                            input_width,
                        );
                        if response.changed()
                            && self.search_query.trim() != self.last_searched_query
                        {
                            self.search_generation = self.search_generation.wrapping_add(1);
                            self.search_in_progress = false;
                            self.search_results.clear();
                            self.current_match_idx = 0;
                            self.last_searched_query.clear();
                        }

                        if self.search_input_focus_requested {
                            response.request_focus();
                            self.search_input_focus_requested = false;
                        }
                        self.search_input_has_focus = response.has_focus();
                        self.apply_search_action(document_viewer::search_input_action(
                            ui, &response,
                        ));
                        self.apply_search_action(document_viewer::search_actions(
                            ui,
                            !self.search_results.is_empty(),
                        ));
                    });

                    if self.search_in_progress || !self.last_searched_query.is_empty() {
                        ui.horizontal(|ui| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                            document_viewer::search_status(
                                ui,
                                self.search_in_progress,
                                !self.last_searched_query.is_empty(),
                                self.current_match_idx,
                                self.search_results.len(),
                            );
                            if let Some(current_match) =
                                self.search_results.get(self.current_match_idx)
                            {
                                ui.add(
                                    egui::Label::new(&current_match.address)
                                        .selectable(false)
                                        .truncate(),
                                )
                                .on_hover_ui(|ui| {
                                    ui.label(&current_match.address);
                                    ui.label(&current_match.text);
                                });
                            }
                        });
                    }
                });
            },
        );
    }

    fn apply_search_action(&mut self, action: Option<SearchAction>) {
        match action {
            Some(SearchAction::Search) => self.execute_search(),
            Some(SearchAction::Previous) => self.previous_match(),
            Some(SearchAction::Next) => self.next_match(),
            Some(SearchAction::Close) => self.close_search(),
            None => {}
        }
    }
}
