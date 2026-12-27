//! Title row: icon, title, engine picker, index status and close button.

use super::layout::{CONTROL_HEIGHT, HEADER_HEIGHT, PADDING_X};
use super::{engine_picker, index_status};
use crate::app::state::ImageViewerApp;
use crate::ui::components::settings_ui::{self, SettingsIcon};
use crate::ui::theme;
use crate::workers::global_search_worker::SearchEngine;
use eframe::egui::{self, RichText};
use rust_i18n::t;

const ICON_SIZE: f32 = 18.0;
const TITLE_SIZE: f32 = 15.0;
const STATUS_SIZE: f32 = 12.0;

/// Returns true when the close button was clicked.
pub(super) fn render(ui: &mut egui::Ui, app: &mut ImageViewerApp) -> bool {
    let colors = theme::settings_colors(ui.ctx());
    // A layout child, not a free `new_child`: the engine picker's drop-down
    // did not open from a free child.
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), HEADER_HEIGHT),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_height(HEADER_HEIGHT);
            ui.add_space(PADDING_X - 4.0);
            row(ui, app, &colors)
        },
    )
    .inner
}

fn row(ui: &mut egui::Ui, app: &mut ImageViewerApp, colors: &theme::SettingsColors) -> bool {
    ui.spacing_mut().item_spacing.x = 8.0;
    ui.spacing_mut().interact_size.y = CONTROL_HEIGHT;

    let (icon_rect, _) =
        ui.allocate_exact_size(egui::Vec2::splat(ICON_SIZE + 4.0), egui::Sense::hover());
    settings_ui::paint_icon(
        ui.painter(),
        SettingsIcon::Search,
        icon_rect.center(),
        ICON_SIZE,
        colors.accent,
    );
    ui.label(
        RichText::new(t!("search.title"))
            .size(TITLE_SIZE)
            .strong()
            .color(colors.text),
    );
    engine_picker::render(ui, app);
    super::saved_searches::button(ui, app);

    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_space(PADDING_X - 10.0);
        let close =
            settings_ui::icon_button(ui, SettingsIcon::Close, &t!("search.close")).clicked();
        crate::ui::components::copy_progress_panel::indicator::search_errors(
            ui,
            &mut app.file_operation_state.copy_panel,
        );

        let search = &app.global_search;
        let fallback = engine_picker::fallback_message(search);
        // The index belongs to MTT: show it only when MTT answers searches.
        if fallback.is_some() || search.engine == SearchEngine::Mtt {
            let parts = index_status::status(search);
            for (index, part) in parts.iter().enumerate().rev() {
                let color = if part.problem {
                    colors.error
                } else {
                    colors.secondary
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(part.text.as_ref())
                            .size(STATUS_SIZE)
                            .color(color),
                    )
                    .truncate(),
                );
                if index > 0 {
                    ui.label(RichText::new("·").size(STATUS_SIZE).color(colors.secondary));
                }
            }
        }
        if let Some(message) = fallback {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (rect, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(14.0), egui::Sense::hover());
                settings_ui::paint_icon(
                    ui.painter(),
                    SettingsIcon::Warning,
                    rect.center(),
                    14.0,
                    colors.warning,
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(message.as_ref())
                            .size(STATUS_SIZE)
                            .color(colors.warning),
                    )
                    .truncate(),
                )
                .on_hover_text(message.as_ref());
            });
        }
        close
    })
    .inner
}
