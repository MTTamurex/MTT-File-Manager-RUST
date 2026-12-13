use std::time::Instant;

use eframe::egui;
use rust_i18n::t;

use super::viewer_app::{DocumentStatus, PdfViewerApp};
use crate::document_viewer::{self, group_separator, PageNavigation};
use crate::ui::components::settings_ui::{SettingsIcon, ToolButton};
use crate::ui::theme;

impl PdfViewerApp {
    pub(super) fn show_toolbar(&mut self, root_ui: &mut egui::Ui) {
        document_viewer::toolbar(root_ui, "pdf_toolbar", |ui| {
            document_viewer::sidebar_toggle(ui, &mut self.sidebar_visible);
            group_separator(ui);
            self.navigation_group(ui);
            group_separator(ui);
            if let Some(layout) = document_viewer::layout_group(ui, self.page_layout) {
                self.set_page_layout(layout);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                self.search_button(ui);
                self.copy_button(ui);
                group_separator(ui);
                self.rotation_group(ui);
            });
        });
    }

    fn navigation_group(&mut self, ui: &mut egui::Ui) {
        match document_viewer::navigation(
            ui,
            self.total_pages as usize,
            self.current_page as usize,
            self.has_next_page(),
            &mut self.page_input,
        ) {
            Some(PageNavigation::First) => self.go_to_page(0),
            Some(PageNavigation::Previous) => self.prev_page(),
            Some(PageNavigation::Input(page)) => {
                self.go_to_page(page.min(self.total_pages.saturating_sub(1) as usize) as u32);
            }
            Some(PageNavigation::Next) => self.next_page(),
            Some(PageNavigation::Last) => self.go_to_page(self.total_pages.saturating_sub(1)),
            None => {}
        }
    }

    fn rotation_group(&mut self, ui: &mut egui::Ui) {
        if ToolButton::new(SettingsIcon::RotateRight, &t!("pdfviewer.rotate_cw"))
            .show(ui)
            .clicked()
        {
            self.rotate_cw();
        }

        let colors = theme::settings_colors(ui.ctx());
        let font = egui::TextStyle::Body.resolve(ui.style());
        let width = ui
            .painter()
            .layout_no_wrap("270°".to_owned(), font.clone(), colors.text)
            .size()
            .x
            + 8.0;
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(width, ui.available_height()),
            egui::Sense::hover(),
        );
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            format!("{}°", self.rotation),
            font,
            colors.text,
        );

        if ToolButton::new(SettingsIcon::RotateLeft, &t!("pdfviewer.rotate_ccw"))
            .show(ui)
            .clicked()
        {
            self.rotate_ccw();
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
            (SettingsIcon::Copy, t!("pdfviewer.copy_selection_hint"))
        } else {
            (SettingsIcon::Copy, t!("pdfviewer.selection_hint"))
        };
        if ToolButton::new(icon, &tooltip)
            .enabled(has_selection)
            .show(ui)
            .clicked()
        {
            self.copy_selection_with_feedback(ui.ctx());
        }
    }

    fn search_button(&mut self, ui: &mut egui::Ui) {
        let tooltip = if self.search_active {
            t!("pdfviewer.search_close")
        } else {
            t!("pdfviewer.search_hint")
        };
        if ToolButton::new(SettingsIcon::Search, &tooltip)
            .enabled(matches!(self.document_status, DocumentStatus::Ready))
            .selected(self.search_active)
            .show(ui)
            .clicked()
        {
            self.toggle_search();
        }
    }
}
