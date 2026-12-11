//! Status bar rendering for the file manager.
//!
//! This module contains the rendering logic for the application status bar.
//! Low-level thread/resource monitoring stays in the background, but those
//! process metrics are intentionally not exposed in the UI.

use crate::ui::components::selection_controls::{self, SelectionControlAction};
use crate::ui::svg_icons::SvgIconManager;
use crate::ui::theme;
use crate::ui::widgets;
use eframe::egui;
use rust_i18n::t;

mod kernel_monitor;

/// Status bar action that needs to be handled by the caller
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StatusBarAction {
    /// Open application settings
    OpenSettings,
    /// Start bulk thumbnail extraction for current folder and subfolders
    BulkThumbnailScan,
    /// Show/hide hidden files toggled
    ShowHiddenChanged,
    /// Clear the active tag filter
    ClearTagFilter,
    /// Select every item in the active panel's current listing
    SelectAll,
    /// Clear the active panel's file selection
    ClearSelection,
    /// Invert selection in the active panel's current listing
    InvertSelection,
    /// No action
    None,
}

/// Renders the application status bar.
/// Returns an action that needs to be handled by the caller.
#[allow(clippy::too_many_arguments)]
pub fn render_status_bar(
    ui: &mut egui::Ui,
    svg_manager: &mut SvgIconManager,
    is_loading_folder: &mut bool,
    total_items: usize,
    current_item_count: usize,
    has_selection: bool,
    is_computer_view: bool,
    is_recycle_bin_view: bool,
    bulk_scan_active: bool,
    show_hidden_files: &mut bool,
    video_preview_active: bool,
    active_tag_filter_name: Option<&str>,
    search_truncated: bool,
    compact_layout: bool,
    shortcuts: &crate::app::shortcuts::ShortcutBindings,
) -> StatusBarAction {
    let mut action = StatusBarAction::None;

    ui.scope(|ui| {
        let hover_color = if ui.visuals().dark_mode {
            theme::color_dark_hover()
        } else {
            theme::color_hover()
        };
        let selection_stroke = egui::Stroke::new(0.0, theme::selection_text_color(ui.ctx()));

        ui.visuals_mut().selection.bg_fill = theme::selection_color(ui.ctx());
        ui.visuals_mut().selection.stroke = selection_stroke;
        ui.visuals_mut().override_text_color = Some(theme::text_color(ui.ctx()));
        ui.visuals_mut().widgets.inactive.bg_fill = egui::Color32::TRANSPARENT;
        ui.visuals_mut().widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
        ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::NONE;
        ui.visuals_mut().widgets.inactive.fg_stroke = egui::Stroke::NONE;
        ui.visuals_mut().widgets.hovered.bg_fill = hover_color;
        ui.visuals_mut().widgets.hovered.weak_bg_fill = hover_color;
        ui.visuals_mut().widgets.hovered.bg_stroke = egui::Stroke::NONE;
        ui.visuals_mut().widgets.hovered.fg_stroke = egui::Stroke::NONE;
        ui.visuals_mut().widgets.active.bg_fill = hover_color;
        ui.visuals_mut().widgets.active.weak_bg_fill = hover_color;
        ui.visuals_mut().widgets.active.bg_stroke = egui::Stroke::NONE;
        ui.visuals_mut().widgets.active.fg_stroke = egui::Stroke::NONE;

        // Keep the background thread-leak monitor alive without exposing
        // low-level process metrics in the status bar.
        kernel_monitor::ensure_running(video_preview_active);

        let bar_rect = ui.max_rect();
        let main_row_rect = if compact_layout {
            egui::Rect::from_min_size(
                egui::pos2(bar_rect.left(), bar_rect.bottom() - 24.0),
                egui::vec2(bar_rect.width(), 24.0),
            )
        } else {
            bar_rect
        };
        let mut main_row_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(main_row_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        main_row_ui.horizontal_centered(|ui| {
            // === LEFTMOST: Settings button ===
            if widgets::toggle_icon_button_sized(
                ui,
                svg_manager,
                "settings",
                false,
                &format!(
                    "{} ({})",
                    t!("status_bar.settings"),
                    shortcuts.label(crate::app::shortcuts::ShortcutAction::OpenSettings)
                ),
                theme::ICON_SIZE_SM,
                1.0,
                0.75,
            )
            .clicked()
            {
                action = StatusBarAction::OpenSettings;
            }

            // === BULK THUMBNAIL SCAN button ===
            // Hidden while thumbnails are switched off: nothing would use them.
            if !is_computer_view && crate::ui::media_previews::thumbnails_enabled(ui.ctx()) {
                ui.scope(|ui| {
                    if bulk_scan_active {
                        ui.disable();
                    }

                    if widgets::toggle_icon_button_sized(
                        ui,
                        svg_manager,
                        "image",
                        bulk_scan_active,
                        &t!("status_bar.bulk_thumbnails"),
                        theme::ICON_SIZE_SM,
                        1.0,
                        0.75,
                    )
                    .clicked()
                    {
                        action = StatusBarAction::BulkThumbnailScan;
                    }
                });
            }

            ui.add(egui::Separator::default().grow(6.0));

            // === SHOW HIDDEN FILES TOGGLE ===
            {
                let should_disable_show_hidden = is_computer_view || is_recycle_bin_view;
                let tooltip = if *show_hidden_files {
                    t!("status_bar.hidden_hide")
                } else {
                    t!("status_bar.hidden_show")
                };
                ui.scope(|ui| {
                    if should_disable_show_hidden {
                        ui.disable();
                    }

                    if widgets::toggle_icon_button_sized(
                        ui,
                        svg_manager,
                        "eye",
                        *show_hidden_files,
                        &tooltip,
                        theme::ICON_SIZE_MD - 2.0,
                        2.0,
                        0.75,
                    )
                    .clicked()
                    {
                        *show_hidden_files = !*show_hidden_files;
                        action = StatusBarAction::ShowHiddenChanged;
                    }
                });
            }

            ui.separator();

            egui::Frame::NONE.show(ui, |ui| {
                if *is_loading_folder {
                    ui.label(t!("status_bar.loading").to_string());
                } else {
                    let item_text = if total_items == 1 {
                        t!("status_bar.item_one").to_string()
                    } else {
                        t!("status_bar.item_many", count = total_items).to_string()
                    };
                    ui.label(item_text);
                    if search_truncated {
                        ui.separator();
                        ui.label(
                            egui::RichText::new(t!(
                                "search_view.truncated",
                                count = crate::workers::subtree_search_worker::SUBTREE_SEARCH_LIMIT
                            ))
                            .color(ui.visuals().warn_fg_color),
                        );
                    }
                }
                if let Some(tag_name) = active_tag_filter_name {
                    ui.separator();
                    if ui
                        .button(t!("tags.filter_active", name = tag_name).to_string())
                        .on_hover_text(t!("tags.clear_filter"))
                        .clicked()
                    {
                        action = StatusBarAction::ClearTagFilter;
                    }
                }
            }); // end Frame
        });

        let selection_row_rect = if compact_layout {
            egui::Rect::from_min_max(
                bar_rect.min,
                egui::pos2(bar_rect.right(), main_row_rect.top()),
            )
        } else {
            bar_rect
        };
        if let Some(selection_action) = selection_controls::render(
            ui,
            selection_row_rect,
            svg_manager,
            current_item_count,
            has_selection,
            shortcuts,
        ) {
            action = match selection_action {
                SelectionControlAction::SelectAll => StatusBarAction::SelectAll,
                SelectionControlAction::Clear => StatusBarAction::ClearSelection,
                SelectionControlAction::Invert => StatusBarAction::InvertSelection,
            };
        }
    });

    action
}
