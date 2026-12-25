use super::super::{display_paths, presentation::filename_label, PROGRESS_INTERVAL};
use crate::domain::cleanup::CleanupSkip;
use crate::infrastructure::windows::file_in_use;
use crate::ui::theme;
use eframe::egui::{self, RichText, Ui};
use mtt_copy_engine::ItemFailure;
use rust_i18n::t;
use std::path::Path;

pub(super) fn show(ui: &mut Ui, items: &[ItemFailure]) {
    rows(ui, items, |item| (&item.path, None, item.reason.clone()));
}

pub(super) fn cleanup(ui: &mut Ui, items: &[CleanupSkip]) {
    let locale = rust_i18n::locale();
    let ctx = ui.ctx().clone();
    rows(ui, items, |item| {
        (
            &item.path,
            item.locked_child.as_deref(),
            cleanup_reason(item, &locale, &ctx),
        )
    });
}

fn cleanup_reason(item: &CleanupSkip, locale: &str, ctx: &egui::Context) -> String {
    let reason = item.reason.as_str();
    if let Some(code) = reason.strip_prefix("shell_error_") {
        return t!("cleanup.skip.shell_error", locale = locale, code = code).into_owned();
    }
    if let Some(users) = &item.file_users {
        match users.programs.get() {
            Some(Some(names)) => {
                return t!("cleanup.skip.in_use_by", locale = locale, programs = names)
                    .into_owned();
            }
            None => {
                file_in_use::request(item.locked_path(), users);
                ctx.request_repaint_after(PROGRESS_INTERVAL);
            }
            Some(None) => {}
        }
    }
    let key = match reason {
        "cancelled" => "cleanup.skip.cancelled",
        "rejected" => "cleanup.skip.rejected",
        "unavailable" => "cleanup.skip.unavailable",
        "reparse_point" => "cleanup.skip.reparse_point",
        "modified_since_scan" => "cleanup.skip.modified_since_scan",
        "content_unverified" => "cleanup.skip.content_unverified",
        "not_recyclable" => "cleanup.skip.not_recyclable",
        "open_panel" => "cleanup.skip.open_panel",
        "in_use" => "cleanup.skip.in_use",
        "access_denied" => "cleanup.skip.access_denied",
        other => return other.to_owned(),
    };
    t!(key, locale = locale).into_owned()
}

fn filename(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
}

fn rows<T>(ui: &mut Ui, items: &[T], details: impl Fn(&T) -> (&Path, Option<&Path>, String)) {
    let colors = theme::settings_colors(ui.ctx());
    egui::Frame::new()
        .fill(colors.control)
        .corner_radius(6.)
        .inner_margin(8)
        .show(ui, |ui| {
            let line = ui.text_style_height(&egui::TextStyle::Body).ceil();
            let spacing = ui.spacing().item_spacing.y;
            let row = 2. * line + spacing;
            egui::ScrollArea::vertical()
                .id_salt("failed_items")
                .max_height(3. * row + 2. * spacing)
                .min_scrolled_height(row)
                .auto_shrink([false, true])
                .show_rows(ui, row, items.len(), |ui, range| {
                    let size = egui::vec2(ui.available_width(), line);
                    for item in &items[range] {
                        let (path, child, reason) = details(item);
                        let mut name = filename(path);
                        let mut tooltip = display_paths::text(&path.to_string_lossy());
                        if let Some(child) = child {
                            name = format!("{name}  ›  {}", filename(child)).into();
                            tooltip.push('\n');
                            tooltip.push_str(&display_paths::text(&child.to_string_lossy()));
                        }
                        ui.add_sized(
                            size,
                            filename_label(RichText::new(name).strong()).halign(egui::Align::Min),
                        )
                        .on_hover_text(tooltip);
                        let reason = RichText::new(reason).color(colors.secondary);
                        ui.add_sized(
                            size,
                            egui::Label::new(reason).truncate().halign(egui::Align::Min),
                        );
                    }
                });
        });
}
