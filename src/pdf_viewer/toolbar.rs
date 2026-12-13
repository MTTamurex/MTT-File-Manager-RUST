//! Top toolbar of the PDF viewer: pages panel, page navigation and page layout
//! on the left; rotation, copy and search on the right. Zoom and fit live in
//! the status bar.

use std::time::Instant;

use eframe::egui;
use rust_i18n::t;

use super::viewer_app::{DocumentStatus, PdfPageLayout, PdfViewerApp};
use crate::ui::components::settings_ui::{tool_separator, SettingsIcon, ToolButton};
use crate::ui::theme;

const ITEM_SPACING: f32 = 2.0;
const GROUP_SPACING: f32 = 6.0;
/// Horizontal room around the digits of the page field.
const PAGE_INPUT_PADDING: f32 = 14.0;
const LABEL_PADDING: f32 = 4.0;

impl PdfViewerApp {
    pub(super) fn show_toolbar(&mut self, root_ui: &mut egui::Ui) {
        let colors = theme::settings_colors(root_ui.ctx());
        let frame = egui::Frame::new()
            .fill(colors.card)
            .inner_margin(egui::Margin::symmetric(8, 4));
        egui::Panel::top("pdf_toolbar")
            .frame(frame)
            .show(root_ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ITEM_SPACING;
                    self.sidebar_toggle(ui);
                    group_separator(ui);
                    self.navigation_group(ui);
                    group_separator(ui);
                    self.layout_group(ui);

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = ITEM_SPACING;
                        self.search_button(ui);
                        self.copy_button(ui);
                        group_separator(ui);
                        self.rotation_group(ui);
                    });
                });
                let rect = ui.max_rect();
                ui.painter().hline(
                    rect.x_range(),
                    rect.bottom() + 4.0,
                    egui::Stroke::new(1.0, colors.card_border),
                );
            });
    }

    fn sidebar_toggle(&mut self, ui: &mut egui::Ui) {
        let tooltip = if self.sidebar_visible {
            t!("pdfviewer.sidebar_hide")
        } else {
            t!("pdfviewer.sidebar_show")
        };
        if ToolButton::new(SettingsIcon::Sidebar, &tooltip)
            .selected(self.sidebar_visible)
            .show(ui)
            .clicked()
        {
            self.sidebar_visible = !self.sidebar_visible;
        }
    }

    fn navigation_group(&mut self, ui: &mut egui::Ui) {
        let has_previous = self.current_page > 0;
        let has_next = self.has_next_page();

        if ToolButton::new(SettingsIcon::ChevronLeft, &t!("pdfviewer.first_page"))
            .doubled()
            .enabled(has_previous)
            .show(ui)
            .clicked()
        {
            self.go_to_page(0);
        }
        if ToolButton::new(SettingsIcon::ChevronLeft, &t!("pdfviewer.previous_page"))
            .enabled(has_previous)
            .show(ui)
            .clicked()
        {
            self.prev_page();
        }

        ui.add_space(GROUP_SPACING - ITEM_SPACING);
        self.page_input_field(ui);
        let colors = theme::settings_colors(ui.ctx());
        ui.add_space(LABEL_PADDING);
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!("/ {}", self.total_pages)).color(colors.secondary),
            )
            .selectable(false),
        );
        ui.add_space(GROUP_SPACING - ITEM_SPACING);

        if ToolButton::new(SettingsIcon::ChevronRight, &t!("pdfviewer.next_page"))
            .enabled(has_next)
            .show(ui)
            .clicked()
        {
            self.next_page();
        }
        if ToolButton::new(SettingsIcon::ChevronRight, &t!("pdfviewer.last_page"))
            .doubled()
            .enabled(self.current_page + 1 < self.total_pages)
            .show(ui)
            .clicked()
        {
            self.go_to_page(self.total_pages.saturating_sub(1));
        }
    }

    /// Editable page number, as wide as the page count needs.
    fn page_input_field(&mut self, ui: &mut egui::Ui) {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let digits = self.total_pages.max(1).to_string().len();
        let digits_width = ui
            .painter()
            .layout_no_wrap("8".repeat(digits), font, egui::Color32::WHITE)
            .size()
            .x;
        let response = ui.add(
            egui::TextEdit::singleline(&mut self.page_input)
                .desired_width(digits_width + PAGE_INPUT_PADDING)
                .horizontal_align(egui::Align::Center),
        );
        self.page_input_has_focus = response.has_focus();
        if response.changed() {
            self.page_input.retain(|ch| ch.is_ascii_digit());
        }

        let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter));
        if response.has_focus() && enter_pressed {
            self.commit_page_input();
            response.request_focus();
        } else if response.lost_focus() {
            self.commit_page_input();
        }
    }

    fn commit_page_input(&mut self) {
        if let Ok(page) = self.page_input.parse::<u32>() {
            self.go_to_page(page.saturating_sub(1));
        } else {
            self.page_input = format!("{}", self.current_page + 1);
        }
    }

    fn layout_group(&mut self, ui: &mut egui::Ui) {
        let single = t!("pdfviewer.view_single");
        let two = t!("pdfviewer.view_two_page");
        let cover = t!("pdfviewer.view_two_page_cover");
        let cover_label = t!("pdfviewer.view_cover_label");
        let options = [
            (PdfPageLayout::OnePage, SettingsIcon::File, &single, None),
            (PdfPageLayout::TwoPage, SettingsIcon::DualPanel, &two, None),
            (
                PdfPageLayout::TwoPageWithCover,
                SettingsIcon::DualPanel,
                &cover,
                Some(&cover_label),
            ),
        ];
        for (layout, icon, tooltip, label) in options {
            let mut button = ToolButton::new(icon, tooltip).selected(self.page_layout == layout);
            if let Some(label) = label {
                button = button.label(label);
            }
            if button.show(ui).clicked() {
                self.set_page_layout(layout);
            }
        }
    }

    /// Laid out right to left: rotate clockwise, angle, rotate counter-clockwise.
    fn rotation_group(&mut self, ui: &mut egui::Ui) {
        if ToolButton::new(SettingsIcon::RotateRight, &t!("pdfviewer.rotate_cw"))
            .show(ui)
            .clicked()
        {
            self.rotate_cw();
        }

        // Sized for the widest angle so the buttons never shift.
        let colors = theme::settings_colors(ui.ctx());
        let font = egui::TextStyle::Body.resolve(ui.style());
        let width = ui
            .painter()
            .layout_no_wrap("270°".to_owned(), font.clone(), colors.text)
            .size()
            .x
            + 2.0 * LABEL_PADDING;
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

pub(super) fn group_separator(ui: &mut egui::Ui) {
    ui.add_space(GROUP_SPACING - ITEM_SPACING);
    tool_separator(ui);
    ui.add_space(GROUP_SPACING - ITEM_SPACING);
}
