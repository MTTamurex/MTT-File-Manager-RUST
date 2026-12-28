use crate::app::state::{FolderLoadError, FolderLoadErrorKind, ImageViewerApp};
use crate::infrastructure::windows::drives::normalize_drive_root_path;
use eframe::egui;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

// The loader expands a bare drive in a navigation request to its root.
// This equivalence belongs to delivery, not to directory cache keys.
pub(super) fn matches_load_path(request: &Path, reported: &Path) -> bool {
    let normalize = |path: &Path| {
        let path = ImageViewerApp::normalize_for_match(path);
        normalize_drive_root_path(Path::new(&path)).unwrap_or(path)
    };
    normalize(request) == normalize(reported)
}

pub(super) fn retire_failed_load(
    generation: &mut usize,
    folder_load_generation: &AtomicUsize,
    inactive_final_items_rebuild_pending: &mut bool,
    in_inactive_panel_context: bool,
    items_rebuild_request_id: &mut usize,
    items_rebuild_in_flight: &mut bool,
) {
    // Failure can overtake batches and rebuilds on their separate channels.
    *generation = crate::app::operations::folder_loading::allocate_folder_load_generation();
    folder_load_generation.store(*generation, Ordering::Relaxed);
    *inactive_final_items_rebuild_pending = false;

    // These two fields always belong to the focused panel, even during a swap.
    if !in_inactive_panel_context {
        *items_rebuild_request_id = items_rebuild_request_id.wrapping_add(1);
        *items_rebuild_in_flight = false;
    }
}

// Only fields exchanged by PanelSnapshot::swap_with_app belong here.
// Selection commands can use the stored paths even after all rows are gone.
macro_rules! clear_failed_selection {
    ($panel:ident) => {{
        $panel.selected_item = None;
        $panel.selected_file = None;
        $panel.multi_selection.clear();
        $panel.selection_anchor = None;
        $panel.miller_columns.clear_selection_anchors();
        $panel.rectangle_selection_state = None;
        $panel.scroll_to_selected = false;
        $panel.selected_thumbnail = None;
        $panel.selected_metadata = None;
        $panel.selected_gif = None;
        $panel.renaming_state = None;
        $panel.focus_rename = false;
    }};
}
#[cfg(test)]
pub(super) use clear_failed_selection;

impl ImageViewerApp {
    fn apply_folder_load_error_to_current_panel(&mut self, failure: FolderLoadError) {
        log::warn!(
            "[FOLDER-LOADING] Current folder load failed: kind={:?} path={} message={:?}",
            failure.kind,
            failure.path.display(),
            failure.message
        );

        retire_failed_load(
            &mut self.generation,
            &self.folder_load_generation,
            &mut self.inactive_final_items_rebuild_pending,
            self.in_inactive_panel_context,
            &mut self.items_rebuild_request_id,
            &mut self.items_rebuild_in_flight,
        );
        self.sync_thumbnail_generation_gate();
        self.clear_incomplete_listing();
        self.folder_load_error = Some(failure);
    }

    pub(in crate::app::operations::message_handler) fn clear_incomplete_listing(&mut self) {
        self.is_loading_folder = false;
        self.pending_all_items_clear = false;
        self.hold_visible_items_until_load_complete = false;
        self.clear_pending_items_rebuild_flags();
        self.clear_listing_for_navigation();
        self.total_items = 0;
        clear_failed_selection!(self);
        if !self.in_inactive_panel_context {
            self.pending_select_path = None;
            self.defer_preview_work_after_selection = false;
            self.last_metadata_request = None;
        }
    }

    pub(super) fn process_folder_load_failures(&mut self, ctx: &egui::Context) -> bool {
        let mut handled_current = false;

        while let Ok((gen_id, failure)) = self.folder_load_failure_receiver.try_recv() {
            if gen_id != self.generation {
                let inactive_gen = self
                    .dual_panel_inactive_state
                    .as_ref()
                    .map(|snapshot| snapshot.generation);
                if !self.dual_panel_enabled || Some(gen_id) != inactive_gen {
                    continue;
                }

                let mut handled_inactive = false;
                self.with_inactive_panel(|app| {
                    let current_path = Path::new(&app.navigation_state.current_path);
                    if matches_load_path(current_path, &failure.path) {
                        app.apply_folder_load_error_to_current_panel(failure.clone());
                        handled_inactive = true;
                    }
                });

                if handled_inactive {
                    self.maybe_clear_pending_deletions();
                    ctx.request_repaint();
                    handled_current = true;
                }
                continue;
            }

            let current_path = Path::new(&self.navigation_state.current_path);
            if !matches_load_path(current_path, &failure.path) {
                continue;
            }

            match failure.kind {
                FolderLoadErrorKind::NotFound => {
                    log::warn!(
                        "[FOLDER-LOADING] Current folder load failed because path vanished: {:?}",
                        failure.path
                    );
                    self.is_loading_folder = false;
                    self.pending_all_items_clear = false;
                    self.hold_visible_items_until_load_complete = false;
                    self.cancel_current_watcher_reload();
                    self.skip_next_auto_reload = false;
                    self.folder_load_error = None;
                    self.navigate_to_nearest_valid_ancestor();
                }
                FolderLoadErrorKind::LockedVolume => {
                    self.cancel_current_watcher_reload();
                    self.skip_next_auto_reload = false;
                    let requested = self
                        .pending_unlock_prompt
                        .take()
                        .is_some_and(|path| matches_load_path(&path, &failure.path));
                    if requested {
                        Self::launch_drive_unlock(&failure.path);
                    }
                    self.apply_folder_load_error_to_current_panel(failure);
                }
                FolderLoadErrorKind::AccessDenied | FolderLoadErrorKind::Other => {
                    self.cancel_current_watcher_reload();
                    self.skip_next_auto_reload = false;
                    self.apply_folder_load_error_to_current_panel(failure);
                }
            }
            self.maybe_clear_pending_deletions();
            ctx.request_repaint();
            handled_current = true;
        }

        handled_current
    }
}
