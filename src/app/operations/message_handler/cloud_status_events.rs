use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;

use crate::app::state::ImageViewerApp;
use crate::domain::file_entry::{FileEntry, SyncStatus};
use crate::infrastructure::onedrive;

/// Rows past each edge of the visible range whose provider state is read too.
const VISIBLE_MARGIN: usize = 16;
/// Rows read when the view does not report its visible range.
const UNKNOWN_RANGE_ROWS: usize = 64;

/// Whether row `index` is on screen or near it. The provider query costs tens
/// of milliseconds per file, too much to refresh every row of a large folder.
fn near_visible(index: usize, visible: Option<(usize, usize)>) -> bool {
    match visible {
        Some((first, last)) => {
            index + VISIBLE_MARGIN >= first && index <= last.saturating_add(VISIBLE_MARGIN)
        }
        None => index < UNKNOWN_RANGE_ROWS,
    }
}

/// Badges from the provider workers: Google Drive overlays, and the state
/// Cloud Files providers report, which attributes alone cannot show (a file
/// open in Office waiting to upload looks fully local).
fn collect_statuses(
    items: &[FileEntry],
    visible: Option<(usize, usize)>,
    ctx: &egui::Context,
) -> HashMap<PathBuf, SyncStatus> {
    items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let status = if onedrive::is_google_drive_sync_path(&item.path) {
                onedrive::google_drive_cached_sync_status(&item.path, ctx)
            } else if item.sync_status != SyncStatus::None
                && near_visible(index, visible)
                && onedrive::is_cloud_files_pin_capable_path(&item.path)
            {
                onedrive::cloud_provider_cached_sync_status(&item.path, ctx)?
            } else {
                return None;
            };
            Some((item.path.clone(), status))
        })
        .collect()
}

fn apply_statuses(
    items: &mut Arc<Vec<FileEntry>>,
    statuses: &HashMap<PathBuf, SyncStatus>,
) -> bool {
    let changed = items.iter().any(|item| {
        statuses
            .get(&item.path)
            .is_some_and(|status| *status != item.sync_status)
    });
    if changed {
        for item in Arc::make_mut(items) {
            if let Some(status) = statuses.get(&item.path) {
                item.sync_status = *status;
            }
        }
    }
    changed
}

impl ImageViewerApp {
    pub(super) fn process_cloud_status_badges(&mut self, ctx: &egui::Context) {
        let statuses = collect_statuses(&self.items, self.visible_index_range, ctx);
        if !statuses.is_empty() {
            apply_statuses(&mut self.all_items, &statuses);
            if apply_statuses(&mut self.items, &statuses) {
                self.items_revision = self.items_revision.wrapping_add(1);
            }
            if let Some(selected) = self.selected_file.as_mut() {
                if let Some(status) = statuses.get(&selected.path) {
                    selected.sync_status = *status;
                }
            }
        }
        if let Some(panel) = self.dual_panel_inactive_state.as_mut() {
            let statuses = collect_statuses(&panel.items, panel.visible_index_range, ctx);
            if !statuses.is_empty() {
                apply_statuses(&mut panel.all_items, &statuses);
                if apply_statuses(&mut panel.items, &statuses) {
                    panel.items_revision = panel.items_revision.wrapping_add(1);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_state_is_read_only_near_the_visible_rows() {
        let visible = Some((100, 120));
        assert!(near_visible(84, visible));
        assert!(!near_visible(83, visible));
        assert!(near_visible(136, visible));
        assert!(!near_visible(137, visible));
        assert!(near_visible(0, None));
        assert!(!near_visible(UNKNOWN_RANGE_ROWS, None));
    }
}
