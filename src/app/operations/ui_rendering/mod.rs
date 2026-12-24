//! UI Rendering bridges - simplified coordination module
//!
//! This module provides bridge implementations between App state and UI views,
//! delegating actual rendering to specialized view modules.

use crate::app::state::ImageViewerApp;
use crate::domain::file_entry::FileEntry;
use crate::ui::cache::FxHashSet;
use eframe::egui;
use std::path::{Path, PathBuf};

pub mod column_list_bridge;
pub mod grid_bridge;
pub mod item_slot_bridge;
mod keyboard_open;
pub mod list_bridge;
pub mod miller_bridge;
mod miller_interactions;
mod miller_selection;

/// Returns whether the details panel changed targets, even within a multi-selection.
fn focus_context_menu_target(
    item: &FileEntry,
    selected_file: &mut Option<FileEntry>,
    selection: &mut FxHashSet<PathBuf>,
    active_panel: bool,
) -> bool {
    if !selection.contains(&item.path) {
        selection.clear();
        selection.insert(item.path.clone());
    }
    let previous = selected_file.replace(item.clone());
    // Both panes share the player, and a right-click keeps the active pane in focus.
    active_panel && previous.is_none_or(|file| file.path != item.path)
}

impl ImageViewerApp {
    fn open_item_context_menu(&mut self, ctx: &egui::Context, idx: usize) {
        let Some(item) = self.items.get(idx) else {
            return;
        };
        self.selected_item = Some(idx);
        let preview_changed = focus_context_menu_target(
            item,
            &mut self.selected_file,
            &mut self.multi_selection,
            !self.in_inactive_panel_context,
        );
        let paths = ordered_context_menu_paths(&item.path, &self.multi_selection);
        let primary_is_directory = item.is_dir || item.drive_info.is_some();
        if preview_changed {
            self.update_selected_thumbnail();
        }

        let operation_directory = PathBuf::from(&self.navigation_state.current_path);
        let pointer_pos = ctx.pointer_latest_pos().unwrap_or(egui::Pos2::ZERO);
        self.populate_context_menu(ctx, &paths, false, Some(idx));
        self.context_menu.open(pointer_pos, Some(idx), paths, false);
        self.context_menu.primary_is_directory = Some(primary_is_directory);
        self.context_menu.operation_directory = Some(operation_directory);
        self.capture_context_menu_panel_origin();
    }
}

fn ordered_context_menu_paths(primary: &Path, selection: &FxHashSet<PathBuf>) -> Vec<PathBuf> {
    let mut paths = vec![primary.to_path_buf()];
    paths.extend(
        selection
            .iter()
            .filter(|path| path.as_path() != primary)
            .cloned(),
    );
    paths
}

// Re-export commonly used types
pub use grid_bridge::*;
pub use list_bridge::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_click_switches_preview_only_when_the_target_changes() {
        let video = FileEntry::from_path("video.mp4".into(), false);
        let other = FileEntry::from_path("image.png".into(), false);
        let mut selection = FxHashSet::from_iter([video.path.clone()]);
        let mut focused = Some(video.clone());

        let changed = focus_context_menu_target(&video, &mut focused, &mut selection, true);
        assert!(!changed);

        let changed = focus_context_menu_target(&other, &mut focused, &mut selection, true);
        assert!(changed);
        assert_eq!(focused.unwrap().path, other.path);
        assert_eq!(selection, [other.path.clone()].into_iter().collect());
    }

    #[test]
    fn right_click_switches_preview_within_a_multi_selection() {
        let video = FileEntry::from_path("video.mp4".into(), false);
        let other = FileEntry::from_path("other.mp4".into(), false);
        let original = FxHashSet::from_iter([video.path.clone(), other.path.clone()]);
        let mut selection = original.clone();
        let mut focused = Some(video);

        let changed = focus_context_menu_target(&other, &mut focused, &mut selection, true);
        assert!(changed);
        assert_eq!(focused.unwrap().path, other.path);
        assert_eq!(selection, original);
    }

    #[test]
    fn right_click_in_inactive_pane_selects_the_target_without_switching_preview() {
        let item = FileEntry::from_path("file.txt".into(), false);
        let mut selection = FxHashSet::default();
        let mut focused = None;

        let changed = focus_context_menu_target(&item, &mut focused, &mut selection, false);
        assert!(!changed);
        assert_eq!(focused.unwrap().path, item.path);
        assert!(selection.contains(&item.path));
    }

    #[test]
    fn context_menu_paths_keep_clicked_item_first() {
        let primary = PathBuf::from(r"C:\folder\clicked");
        let mut selection = FxHashSet::default();
        selection.insert(PathBuf::from(r"C:\folder\other"));
        selection.insert(primary.clone());

        let paths = ordered_context_menu_paths(&primary, &selection);
        assert_eq!(paths.first().map(PathBuf::as_path), Some(primary.as_path()));
        assert_eq!(paths.len(), 2);
        assert!(paths.contains(&Path::new(r"C:\folder\other").to_path_buf()));
    }
}
