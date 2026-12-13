use std::time::Instant;

use eframe::egui;
use rust_i18n::t;

use super::{DocxViewerApp, PageLayout};
use crate::document_viewer::{self, group_separator, PageNavigation, ZOOM_STEP};
use crate::ui::components::settings_ui::{SettingsIcon, ToolButton};

impl DocxViewerApp {
    pub(super) fn set_page(&mut self, page: usize) {
        let Some(last) = self.page_sizes.len().checked_sub(1) else {
            return;
        };
        self.current_page = page.min(last);
        self.page_input.reset(self.current_page);
        self.scroll_to_match = None;
        self.reading_fraction = egui::Vec2::ZERO;
        self.scroll_to_page = Some(self.current_page);
    }

    fn spread_start(&self) -> usize {
        let page = self.current_page;
        match self.page_layout {
            PageLayout::OnePage => page,
            PageLayout::TwoPage => page - page % 2,
            PageLayout::TwoPageWithCover if page == 0 => 0,
            PageLayout::TwoPageWithCover => 1 + ((page - 1) / 2) * 2,
        }
    }

    fn previous_page(&self) -> usize {
        let start = self.spread_start();
        if self.page_layout.uses_two_pages() {
            start.saturating_sub(2)
        } else {
            start.saturating_sub(1)
        }
    }

    fn next_page(&self) -> usize {
        if !self.page_layout.uses_two_pages()
            || (self.page_layout == PageLayout::TwoPageWithCover && self.current_page == 0)
        {
            self.current_page + 1
        } else {
            self.spread_start() + 2
        }
    }

    pub(super) fn handle_keyboard(&mut self, ctx: &egui::Context) {
        if self.page_input.has_focus || self.search_input_has_focus {
            return;
        }
        if self.sidebar.keyboard_focus && self.sidebar.visible {
            let (previous, next) = ctx.input_mut(|input| {
                let previous = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
                    || input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft);
                let next = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
                    || input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight);
                (previous, next)
            });
            if previous {
                self.set_page(self.current_page.saturating_sub(1));
            } else if next {
                self.set_page(self.current_page + 1);
            }
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let action = ctx.input(|input| {
            let control = input.modifiers.ctrl || input.modifiers.command;
            if control && input.key_pressed(egui::Key::Home) {
                Some(PageNavigation::First)
            } else if control && input.key_pressed(egui::Key::End) {
                Some(PageNavigation::Last)
            } else if input.key_pressed(egui::Key::PageUp) {
                Some(PageNavigation::Previous)
            } else if input.key_pressed(egui::Key::PageDown) {
                Some(PageNavigation::Next)
            } else {
                None
            }
        });
        self.navigate(action);

        ctx.input(|input| {
            if !(input.modifiers.ctrl || input.modifiers.command) {
                return;
            }
            if input.key_pressed(egui::Key::Plus) || input.key_pressed(egui::Key::Equals) {
                self.change_zoom(ZOOM_STEP);
            } else if input.key_pressed(egui::Key::Minus) {
                self.change_zoom(1.0 / ZOOM_STEP);
            } else if input.key_pressed(egui::Key::Num0) {
                self.set_custom_zoom(1.0);
            }
        });
    }

    pub(super) fn show_toolbar(&mut self, root_ui: &mut egui::Ui) {
        document_viewer::toolbar(root_ui, "docx_toolbar", |ui| {
            document_viewer::sidebar_toggle(ui, &mut self.sidebar.visible);
            group_separator(ui);
            let action = document_viewer::navigation(
                ui,
                self.page_sizes.len(),
                self.current_page,
                self.next_page() < self.page_sizes.len(),
                &mut self.page_input,
            );
            self.navigate(action);
            group_separator(ui);
            if let Some(layout) = document_viewer::layout_group(ui, self.page_layout) {
                if self.page_layout != layout {
                    self.page_layout = layout;
                    self.page_rows = None;
                    self.set_page(self.current_page);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let tooltip = if self.search_active {
                    t!("docxviewer.search_close")
                } else {
                    t!("docxviewer.search_hint")
                };
                if ToolButton::new(SettingsIcon::Search, &tooltip)
                    .selected(self.search_active)
                    .show(ui)
                    .clicked()
                {
                    self.toggle_search();
                }
                self.copy_button(ui);
            });
        });
    }

    fn navigate(&mut self, action: Option<PageNavigation>) {
        match action {
            Some(PageNavigation::First) => self.set_page(0),
            Some(PageNavigation::Previous) => self.set_page(self.previous_page()),
            Some(PageNavigation::Next) if self.next_page() < self.page_sizes.len() => {
                self.set_page(self.next_page());
            }
            Some(PageNavigation::Last) => self.set_page(self.page_sizes.len().saturating_sub(1)),
            Some(PageNavigation::Input(page)) => self.set_page(page),
            _ => {}
        }
    }

    fn copy_button(&mut self, ui: &mut egui::Ui) {
        let has_selection = self.has_text_selection();
        let copied = has_selection
            && self
                .copy_feedback_until
                .is_some_and(|until| Instant::now() < until);
        let (icon, tooltip) = if copied {
            (SettingsIcon::CheckCircle, t!("pdfviewer.copy_done"))
        } else if has_selection {
            (SettingsIcon::Copy, t!("docxviewer.copy_selection_hint"))
        } else {
            (SettingsIcon::Copy, t!("docxviewer.selection_hint"))
        };
        if ToolButton::new(icon, &tooltip)
            .enabled(has_selection)
            .show(ui)
            .clicked()
        {
            self.copy_selection_with_feedback(ui.ctx());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::ZoomMode;
    use super::*;
    use crate::document_viewer::{MAX_ZOOM, MIN_ZOOM};

    #[test]
    fn ctrl_zero_switches_to_actual_size_and_zoom_uses_pdf_limits() {
        let mut app = DocxViewerApp::new(std::path::PathBuf::new(), false);
        app.effective_zoom = 0.65;
        let modifiers = egui::Modifiers::CTRL;
        let input = egui::RawInput {
            modifiers,
            events: vec![egui::Event::Key {
                key: egui::Key::Num0,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        };
        let _ = egui::Context::default().run_ui(input, |ui| app.handle_keyboard(ui.ctx()));

        assert!(app.zoom_mode == ZoomMode::Custom);
        assert_eq!(app.zoom, 1.0);
        app.set_custom_zoom(0.01);
        assert_eq!(app.zoom, MIN_ZOOM);
        app.set_custom_zoom(8.0);
        assert_eq!(app.zoom, MAX_ZOOM);
    }
}
