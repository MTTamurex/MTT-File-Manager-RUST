//! Several items selected: count in the header and their total size.

use super::header::{self, Header, Subtitle};
use super::section::Blocks;
use super::summary::{hero, note};
use crate::app::folder_size_state::SelectionSizeSummary;
use crate::infrastructure::windows::format_size;
use crate::ui::components::settings_ui::SettingsIcon;
use eframe::egui;
use rust_i18n::t;

pub(crate) fn render(ui: &mut egui::Ui, count: usize, size: SelectionSizeSummary) {
    let _ = header::render(
        ui,
        Header {
            path: Default::default(),
            texture: None,
            symbol: SettingsIcon::Copy,
            tag_color: None,
            viewer: None,
            title: t!("preview.items_selected", count = count).to_string(),
            subtitle: Subtitle::Text(t!("preview.select_item").to_string()),
            buttons: Vec::new(),
        },
    );
    let mut blocks = Blocks::default();
    blocks.start(ui);
    hero(
        ui,
        &format_size(size.total_size),
        &t!("inspector.total_size"),
    );
    let mut states = Vec::new();
    if size.pending_folders > 0 {
        states.push(t!("file_info.calculating"));
    }
    if size.unavailable_items > 0 {
        states.push(t!("file_info.unavailable"));
    }
    if size.suspended_folders > 0 {
        states.push(t!("file_info.size_suspended_deletion"));
    }
    if !states.is_empty() {
        ui.horizontal(|ui| {
            if size.pending_folders > 0 {
                ui.spinner();
            }
            note(ui, &states.join(" · "));
        });
    }
}
