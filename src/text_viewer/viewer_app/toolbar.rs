//! Top toolbar of the text viewer: word wrap and go to line on the left,
//! search on the right. File details and font size live in the status bar.

use eframe::egui;
use rust_i18n::t;

use super::TextViewerApp;
use crate::ui::components::settings_ui::{tool_separator, SettingsIcon, ToolButton};
use crate::ui::theme;

const ITEM_SPACING: f32 = 2.0;
const GROUP_SPACING: f32 = 6.0;

impl TextViewerApp {
    /// Returns the rect of the go-to-line button, where its panel opens.
    pub(super) fn show_toolbar(&mut self, root_ui: &mut egui::Ui) -> egui::Rect {
        let colors = theme::settings_colors(root_ui.ctx());
        let frame = egui::Frame::new()
            .fill(colors.card)
            .inner_margin(egui::Margin::symmetric(8, 4));
        egui::Panel::top("text_toolbar")
            .frame(frame)
            .show(root_ui, |ui| {
                let goto_rect = ui
                    .horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = ITEM_SPACING;
                        if self.shows_source_controls() {
                            self.word_wrap_button(ui);
                            group_separator(ui);
                        }
                        let goto_rect = self.goto_button(ui);

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            self.search_button(ui);
                        });
                        goto_rect
                    })
                    .inner;
                let rect = ui.max_rect();
                ui.painter().hline(
                    rect.x_range(),
                    rect.bottom() + 4.0,
                    egui::Stroke::new(1.0, colors.card_border),
                );
                goto_rect
            })
            .inner
    }

    /// Word wrap applies to source rows only, so it is hidden while Markdown
    /// is shown formatted.
    fn shows_source_controls(&self) -> bool {
        !self.is_markdown
            || self.search_is_open()
            || self.goto_open
            || self.scroll_to_line.is_some()
    }

    fn word_wrap_button(&mut self, ui: &mut egui::Ui) {
        let tooltip = if self.word_wrap {
            t!("textviewer.wrap_disable")
        } else {
            t!("textviewer.wrap_enable")
        };
        if ToolButton::new(SettingsIcon::TextWrap, &tooltip)
            .label(&t!("textviewer.wrap_label"))
            .selected(self.word_wrap)
            .show(ui)
            .clicked()
        {
            self.word_wrap = !self.word_wrap;
        }
    }

    fn goto_button(&mut self, ui: &mut egui::Ui) -> egui::Rect {
        let response = ToolButton::new(SettingsIcon::ListOrdered, &t!("textviewer.goto_hint"))
            .label(&t!("textviewer.goto_title"))
            .selected(self.goto_open)
            .show(ui);
        if response.clicked() {
            self.toggle_goto();
        }
        response.rect
    }

    fn search_button(&mut self, ui: &mut egui::Ui) {
        let tooltip = if self.search_is_open() {
            t!("textviewer.search_close")
        } else {
            t!("textviewer.search_hint")
        };
        if ToolButton::new(SettingsIcon::Search, &tooltip)
            .label(&t!("textviewer.search_button"))
            .selected(self.search_is_open())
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

/// Surface of the floating search and go-to-line panels.
pub(super) fn floating_panel_frame(ctx: &egui::Context) -> egui::Frame {
    let colors = theme::settings_colors(ctx);
    egui::Frame::new()
        .fill(colors.card)
        .stroke(egui::Stroke::new(1.0, colors.card_border))
        .corner_radius(8)
        .inner_margin(egui::Margin::same(6))
        .shadow(egui::Shadow {
            offset: [0, 2],
            blur: 8,
            spread: 0,
            color: egui::Color32::from_black_alpha(40),
        })
}
