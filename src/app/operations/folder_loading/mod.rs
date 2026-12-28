//! Folder loading: load_folder, filter_items, sort_items, refresh
//!
//! This module handles scanning folders, filtering results, sorting, and manual refresh triggers.

use crate::app::state::ImageViewerApp;
use std::borrow::Cow;
use std::path::Path;

mod folder_scan;
mod guards;
mod load_pipeline;
mod refresh;
mod size_sorting;
mod view_updates;

#[cfg(test)]
mod tests;

fn preserve_empty_listing_on_reload(
    is_loading: bool,
    hold_visible_items: bool,
    has_load_error: bool,
) -> bool {
    !has_load_error && (!is_loading || hold_visible_items)
}

// EST-02: pool workers run the pipeline body directly.
pub(in crate::app) use guards::allocate_folder_load_generation;
pub(crate) use load_pipeline::run_folder_load_pipeline;

/// Only a navigation request can stand for a drive root. Event paths and
/// storage keys retain their own spelling, including drive-relative paths.
pub(super) fn tab_listing_path<S: AsRef<Path> + ?Sized>(view: &S) -> Cow<'_, Path> {
    let path = view.as_ref();
    match path.as_os_str().as_encoded_bytes() {
        [letter, b':'] if letter.is_ascii_alphabetic() => {
            Cow::Owned(load_pipeline::directory_path(&path.to_string_lossy()))
        }
        _ => Cow::Borrowed(path),
    }
}

impl ImageViewerApp {
    pub fn load_folder(&mut self, force_refresh: bool) {
        self.load_folder_with_icon_trim(force_refresh, true, false);
    }

    pub fn reload_current_folder_preserving_icon_cache(&mut self) {
        // An empty, completed listing is still a valid visual snapshot. Do not
        // replace it with the initial-loading screen during a same-folder reload.
        // A restart of an initial load (or a failed load) has no snapshot to keep.
        let preserve_empty_listing = preserve_empty_listing_on_reload(
            self.is_loading_folder,
            self.hold_visible_items_until_load_complete,
            self.folder_load_error.is_some(),
        );
        self.load_folder_with_icon_trim(false, false, preserve_empty_listing);
    }

    fn load_folder_with_icon_trim(
        &mut self,
        force_refresh: bool,
        trim_icons: bool,
        preserve_empty_listing: bool,
    ) {
        let mut diagnostic_stage =
            crate::infrastructure::diagnostic_logger::navigation_trace::Stage::new(
                "folder_load_guards",
            );
        if let Some(tag_id) =
            crate::domain::special_paths::tag_id_from_view_path(&self.navigation_state.current_path)
        {
            self.setup_tag_view(tag_id);
            return;
        }
        if crate::domain::special_paths::is_search_view_path(&self.navigation_state.current_path) {
            self.setup_search_view();
            return;
        }
        if self.should_skip_folder_load(force_refresh) {
            return;
        }
        self.mark_folder_load_started(force_refresh);
        self.bump_folder_load_generation();

        diagnostic_stage.lap("folder_load_reset_caches");
        self.reset_folder_loading_state(force_refresh, trim_icons, preserve_empty_listing);

        diagnostic_stage.lap("folder_load_submit");
        self.start_folder_load_pipeline(force_refresh, true);
    }

    /// Lightweight folder load for the **inactive** dual panel.
    ///
    /// Unlike `load_folder`, this does NOT clear shared caches
    /// (`loading_set`, `pending_upload_set`, `pending_thumbnails`, icons,
    /// `scanned_folders`, etc.) which belong to the active panel's thumbnail
    /// pipeline.  Clearing them would nuke in-progress thumbnail work for the
    /// active panel and cause persistent thumbnail display corruption.
    pub fn load_folder_for_inactive(&mut self) {
        self.load_folder_for_inactive_with_snapshot(false);
    }

    /// Same-folder refresh, retaining a completed empty view in the inactive pane.
    pub(in crate::app::operations) fn reload_folder_for_inactive(&mut self) {
        let preserve_empty_listing = preserve_empty_listing_on_reload(
            self.is_loading_folder,
            self.hold_visible_items_until_load_complete,
            self.folder_load_error.is_some(),
        );
        self.loaded_path.clear();
        self.load_folder_for_inactive_with_snapshot(preserve_empty_listing);
    }

    fn load_folder_for_inactive_with_snapshot(&mut self, preserve_empty_listing: bool) {
        if let Some(tag_id) =
            crate::domain::special_paths::tag_id_from_view_path(&self.navigation_state.current_path)
        {
            self.setup_tag_view(tag_id);
            return;
        }
        if crate::domain::special_paths::is_search_view_path(&self.navigation_state.current_path) {
            self.setup_search_view();
            return;
        }
        if self.should_skip_folder_load(false) {
            return;
        }
        self.mark_folder_load_started(false);
        self.bump_folder_load_generation();

        // Reset ONLY per-panel state; leave shared caches untouched.
        let preserve_visual_pipeline = !self.items.is_empty();
        self.pending_all_items_clear = true;
        self.hold_visible_items_until_load_complete =
            preserve_visual_pipeline || preserve_empty_listing;
        if !preserve_visual_pipeline {
            self.selected_item = None;
            self.total_items = 0;
        }
        self.is_loading_folder = true;
        self.folder_load_error = None;
        self.loading_started_at = std::time::Instant::now();
        self.pending_items_rebuild = false;
        self.pending_items_count = 0;
        self.inactive_final_items_rebuild_pending = false;
        self.last_items_rebuild = std::time::Instant::now();

        self.start_folder_load_pipeline(false, false);
    }
}
