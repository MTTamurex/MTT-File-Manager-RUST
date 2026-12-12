//! Footer: the current state on the left, the actions on the right.
use super::chrome::{self, PADDING, SECONDARY_SIZE};
use super::*;
use crate::app::folder_export_state::ExportStatus;
use crate::ui::components::settings_ui::{self as kit, SettingsIcon};
use crate::ui::theme;
use egui::{Color32, RichText};

const FOOTER_PADDING_Y: f32 = 10.0;

pub(super) enum Action {
    None,
    Export,
    Cancel,
    Close,
}

enum Visual {
    Icon(SettingsIcon),
    Spinner,
}

/// The one state that applies now: a running job, the last result, a
/// problem that blocks exporting, or a summary of what would be exported.
struct Status {
    visual: Visual,
    color: Color32,
    title: String,
    detail: String,
}

/// Whether exporting is possible with the current configuration.
pub(super) fn can_export(state: &FolderExportState) -> bool {
    !state.selected_only || !state.selected_paths.is_empty()
}

fn summary(state: &FolderExportState) -> String {
    let format = match state.options.format {
        Format::Csv => "CSV",
        Format::Tsv => "TSV",
        Format::Text => "TXT",
        Format::Html => "HTML",
    };
    let count = state.options.exported_indices().len();
    let scope = match (state.selected_only, state.options.recursive) {
        (true, false) => t!(
            "export_listing.selected",
            count = state.selected_paths.len()
        )
        .into_owned(),
        (true, true) => format!(
            "{} · {}",
            t!(
                "export_listing.selected",
                count = state.selected_paths.len()
            ),
            t!("export_listing.recursive")
        ),
        (false, true) => t!("export_listing.recursive").into_owned(),
        (false, false) => t!("export_listing.current_folder").into_owned(),
    };
    format!(
        "{format} · {} · {scope}",
        t!("export_listing.column_count", count = count)
    )
}

fn status(state: &FolderExportState, ctx: &egui::Context) -> Status {
    let colors = theme::settings_colors(ctx);
    if let Some(job) = &state.job {
        let items = job.progress.items.load(Ordering::Relaxed);
        let (title, detail) = if job.progress.calculating_sizes.load(Ordering::Relaxed) {
            (
                t!("export_listing.calculating_sizes"),
                t!("export_listing.calculating_sizes_detail"),
            )
        } else if items == 0 {
            (
                t!("export_listing.preparing"),
                t!("export_listing.preparing_detail"),
            )
        } else {
            (
                t!("export_listing.preparing"),
                t!("export_listing.progress", count = items),
            )
        };
        return Status {
            visual: Visual::Spinner,
            color: colors.accent,
            title: title.into(),
            detail: detail.into(),
        };
    }
    let (icon, color, title, detail) = match &state.status {
        Some(ExportStatus::Completed {
            count,
            skipped,
            clipboard,
        }) => (
            if *clipboard {
                SettingsIcon::Clipboard
            } else {
                SettingsIcon::CheckCircle
            },
            colors.success,
            if *clipboard {
                t!("export_listing.copied")
            } else {
                t!("export_listing.saved")
            },
            t!("export_listing.completed", count = count, skipped = skipped),
        ),
        Some(ExportStatus::Failed(ExportError::Cancelled)) => (
            SettingsIcon::Info,
            colors.secondary,
            t!("export_listing.cancelled_title"),
            t!("export_listing.cancelled"),
        ),
        Some(ExportStatus::Failed(error)) => (
            SettingsIcon::Close,
            colors.error,
            t!("export_listing.failed"),
            error_text(error),
        ),
        Some(ExportStatus::ClipboardFailed) => (
            SettingsIcon::Close,
            colors.error,
            t!("export_listing.failed"),
            t!("export_listing.clipboard_error"),
        ),
        None if !can_export(state) => (
            SettingsIcon::Warning,
            colors.warning,
            t!("export_listing.no_items"),
            t!("export_listing.no_items_detail"),
        ),
        None => (
            SettingsIcon::CheckCircle,
            colors.success,
            t!("export_listing.ready"),
            summary(state).into(),
        ),
    };
    Status {
        visual: Visual::Icon(icon),
        color,
        title: title.into(),
        detail: detail.into(),
    }
}

pub(super) fn height(ui: &egui::Ui) -> f32 {
    let lines = 2.0 * chrome::text_height(ui) + 2.0;
    chrome::button_height(ui).max(lines) + 2.0 * FOOTER_PADDING_Y + 1.0
}

pub(super) fn render(ui: &mut egui::Ui, state: &FolderExportState) -> Action {
    let busy = state.job.is_some();
    let status = status(state, ui.ctx());
    let mut action = Action::None;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(
            PADDING as i8,
            FOOTER_PADDING_Y as i8,
        ))
        .show(ui, |ui| {
            let height = height(ui) - 2.0 * FOOTER_PADDING_Y - 1.0;
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), height),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    ui.spacing_mut().button_padding.x = 16.0;
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let primary = if state.clipboard {
                        t!("export_listing.copy_report")
                    } else {
                        t!("export_listing.export_report")
                    };
                    let secondary = if busy {
                        t!("export_listing.cancel")
                    } else {
                        t!("export_listing.close")
                    };
                    // Sized for every label they can show, so they never resize.
                    let size = chrome::button_size(
                        ui,
                        &[
                            &t!("export_listing.copy_report"),
                            &t!("export_listing.export_report"),
                            &t!("export_listing.cancel"),
                            &t!("export_listing.close"),
                        ],
                    );
                    if chrome::primary_button(ui, &primary, size, !busy && can_export(state))
                        .clicked()
                    {
                        action = Action::Export;
                    }
                    if chrome::secondary_button(ui, &secondary, size).clicked() {
                        action = if busy { Action::Cancel } else { Action::Close };
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        paint_status(ui, &status);
                    });
                },
            );
        });
    action
}

fn paint_status(ui: &mut egui::Ui, status: &Status) {
    let colors = theme::settings_colors(ui.ctx());
    ui.spacing_mut().item_spacing.x = 10.0;
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(20.0), egui::Sense::hover());
    match status.visual {
        Visual::Icon(icon) => {
            kit::paint_icon(ui.painter(), icon, rect.center(), 18.0, status.color)
        }
        Visual::Spinner => egui::Spinner::new()
            .size(16.0)
            .color(status.color)
            .paint_at(ui, rect),
    }
    let response = ui
        .vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(
                egui::Label::new(RichText::new(&status.title).strong().color(colors.text))
                    .truncate(),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(&status.detail)
                        .size(SECONDARY_SIZE)
                        .color(colors.secondary),
                )
                .truncate(),
            );
        })
        .response;
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Label,
            true,
            format!("{}. {}", status.title, status.detail),
        )
    });
}
