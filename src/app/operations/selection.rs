//! Selection state management
//!
//! This module handles updates to the selected item, including thumbnail syncing and clearing selection state.
//!
//! Selection changes affect only the owner tab's embedded preview. Starting
//! playback in another tab replaces the preview and transfers ownership.

use crate::app::state::{ImageViewerApp, PendingVideoPlayerAction};
use crate::domain::file_entry::FileEntry;
use crate::ui::cache::FxHashSet;
use crate::ui::preview_panel::ts_preview::{self, Status as TsStatus};
use std::path::Path;

mod detail_thumbnail;
#[cfg(test)]
mod selected_entry_tests;

fn inverted_visible_selection<'a>(
    visible_paths: impl Iterator<Item = &'a std::path::PathBuf>,
    selected_paths: &FxHashSet<std::path::PathBuf>,
) -> FxHashSet<std::path::PathBuf> {
    visible_paths
        .filter(|path| !selected_paths.contains(*path))
        .cloned()
        .collect()
}

enum SelectedPreviewOverlayAction {
    None,
    WaitForSignature,
    BlockedInArchive,
    PlayMedia(std::path::PathBuf),
    OpenPdf(std::path::PathBuf),
    OpenDocx(std::path::PathBuf),
    OpenXlsx(std::path::PathBuf),
    OpenImage(std::path::PathBuf),
    OpenText(std::path::PathBuf),
}

fn normalize_selection_path(path: &Path) -> String {
    let path = path.to_string_lossy().to_lowercase();
    path.strip_prefix(r"\\?\")
        .unwrap_or(path.as_ref())
        .to_string()
}

pub(super) fn selected_paths_match(left: &Path, right: &Path) -> bool {
    left == right || normalize_selection_path(left) == normalize_selection_path(right)
}

fn selected_entry_index(items: &[FileEntry], selected_path: &Path) -> Option<usize> {
    let exact = items.iter().position(|item| item.path == selected_path);
    if exact.is_some() || items.is_empty() {
        return exact;
    }

    // A parent alias can hide an exact leaf among case-sensitive siblings.
    let key = normalize_selection_path(selected_path);
    let name = selected_path.file_name();
    let mut same_name = None;
    let mut variant = None;
    let mut ambiguous_variant = false;
    for (index, item) in items.iter().enumerate() {
        if normalize_selection_path(&item.path) != key {
            continue;
        }
        if item.path.file_name() == name {
            let first = *same_name.get_or_insert(index);
            if items[first].path != item.path {
                return None;
            }
        } else {
            let first = *variant.get_or_insert(index);
            ambiguous_variant |= items[first].path != item.path;
        }
    }
    same_name.or(variant.filter(|_| !ambiguous_variant))
}

fn visible_selected_entry_index(
    items: &[FileEntry],
    all_items: &[FileEntry],
    selected_path: &Path,
) -> Option<usize> {
    let index = selected_entry_index(items, selected_path)?;
    let visible_path = items[index].path();
    if visible_path == selected_path || all_items.is_empty() || std::ptr::eq(items, all_items) {
        return Some(index);
    }

    // A stale or filtered list can hide an exact path or an ambiguous parent alias.
    let full_index = selected_entry_index(all_items, selected_path)?;
    (all_items[full_index].path == visible_path).then_some(index)
}

fn selected_path_is_in_miller_ancestor(current_path: &Path, selected_path: &Path) -> bool {
    selected_path.parent().is_some_and(|selected_parent| {
        current_path
            .ancestors()
            .skip(1)
            .any(|ancestor| selected_paths_match(ancestor, selected_parent))
    })
}

fn selected_entry_content_changed(old: &FileEntry, new: &FileEntry) -> bool {
    old.is_dir != new.is_dir
        || old.size != new.size
        || old.modified != new.modified
        || old.created != new.created
}

fn selected_entry_display_changed(old: &FileEntry, new: &FileEntry) -> bool {
    selected_entry_content_changed(old, new)
        || old.name != new.name
        || old.folder_cover != new.folder_cover
        || old.drive_info != new.drive_info
        || old.sync_status != new.sync_status
        || old.is_hidden != new.is_hidden
}

impl ImageViewerApp {
    pub(crate) fn invalidate_changed_path_preview_state(&mut self, path: &Path) {
        self.invalidate_metadata_for_path(path);
        let path = path.to_path_buf();
        self.invalidate_thumbnail_paths([&path]);

        crate::app::live_file_size::invalidate_live_file_size(
            &path,
            &mut self.live_file_size_cache,
            &mut self.live_file_size_loading,
        );

        if self
            .selected_file
            .as_ref()
            .is_some_and(|selected| selected_paths_match(&selected.path, &path))
        {
            self.selected_thumbnail = None;
            self.selected_gif = None;
            self.gif_manager.unload_all();
        }
        if self.last_file_hash_selection.as_ref() == Some(&path) {
            self.selected_file_hash = None;
            self.file_hash_loading.remove(&path);
        }
    }

    fn replace_selected_file_with_fresh_entry(&mut self, fresh_entry: FileEntry) -> bool {
        let Some(current) = self.selected_file.as_ref() else {
            return false;
        };
        if !selected_paths_match(&current.path, &fresh_entry.path) {
            return false;
        }

        let content_changed = selected_entry_content_changed(current, &fresh_entry);
        let display_changed = selected_entry_display_changed(current, &fresh_entry);
        if !display_changed {
            return false;
        }

        let fresh_path = fresh_entry.path.clone();
        if content_changed {
            self.invalidate_changed_path_preview_state(&fresh_path);
            if !fresh_entry.is_dir {
                self.enqueue_disk_cache_invalidations_forced(vec![fresh_path]);
            }
        }

        self.selected_file = Some(fresh_entry);
        self.update_video_visibility();
        self.ui_ctx.request_repaint();
        true
    }

    pub(crate) fn sync_selected_file_from_all_items(&mut self) -> bool {
        let Some(index) = self
            .selected_file
            .as_ref()
            .and_then(|selected| selected_entry_index(&self.all_items, &selected.path))
        else {
            return false;
        };

        self.replace_selected_file_with_fresh_entry(self.all_items[index].clone())
    }

    /// Keeps the visible focus index aligned with the currently selected file.
    ///
    /// When filtering or sorting changes the current `items` snapshot, the old
    /// numeric `selected_item` index may now point to a different row/tile. The
    /// preview panel should continue following `selected_file`, but the list/grid
    /// focus ring must only appear if that same file is still visible.
    pub fn reconcile_visible_selection_index(&mut self) {
        let resolved_index = self.selected_file.as_ref().and_then(|selected| {
            visible_selected_entry_index(&self.items, &self.all_items, &selected.path)
        });
        let is_miller_ancestor_selection = resolved_index.is_none()
            && matches!(self.view_mode, crate::domain::file_entry::ViewMode::Miller)
            && self.selected_file.as_ref().is_some_and(|selected| {
                let current_path = Path::new(&self.navigation_state.current_path);
                let Some(parent) = selected.path.parent() else {
                    return false;
                };
                selected_path_is_in_miller_ancestor(current_path, &selected.path)
                    && self
                        .miller_columns
                        .listing_contains_path(parent, &selected.path)
                        .unwrap_or(true)
            });

        if let Some(index) = resolved_index {
            if let Some(fresh_entry) = self.items.get(index).cloned() {
                self.replace_selected_file_with_fresh_entry(fresh_entry);
            }
        }

        if self.selected_item == resolved_index
            && (resolved_index.is_some()
                || self.selected_file.is_none()
                || is_miller_ancestor_selection)
        {
            return;
        }

        self.selected_item = resolved_index;

        if self.multi_selection.len() <= 1 {
            self.selection_anchor = resolved_index;
        }

        if resolved_index.is_none() {
            self.scroll_to_selected = false;
            self.scroll_request = crate::app::state::ScrollRequest::None;

            // When the selected file is not in the visible items but we have
            // data (all_items non-empty), the file was filtered out by search.
            // Clear the selection so the preview panel shows "no selection"
            // instead of stale data from the previously selected file.
            if !is_miller_ancestor_selection
                && self.selected_file.is_some()
                && !self.all_items.is_empty()
            {
                self.selected_file = None;
                self.selected_metadata = None;
                self.multi_selection.clear();
                self.update_selected_thumbnail();
            }
        }
    }

    fn reload_session_volume_from_db(&mut self) {
        if let Some(vol_str) = self.app_state_db.get_preference("media_volume") {
            if let Ok(vol) = vol_str.parse::<f32>() {
                self.session_volume = vol.clamp(0.0, 1.0);
            }
        }
    }

    fn execute_pending_video_player_action(&mut self) -> bool {
        let Some(action) = self.pending_video_player_action.take() else {
            return true;
        };

        match action {
            PendingVideoPlayerAction::StandaloneFile {
                path,
                position,
                volume_override,
            } => {
                let volume = volume_override
                    .unwrap_or(self.session_volume)
                    .clamp(0.0, 1.0);
                if let Some(child) = crate::video_player::open_video_player(path, position, volume)
                {
                    if matches!(
                        self.media_preview.as_ref(),
                        Some(crate::ui::components::media_preview::MediaPreview::Video(_))
                    ) {
                        self.destroy_media_preview();
                    }
                    self.video_player_process = Some(child);
                    true
                } else {
                    false
                }
            }
            PendingVideoPlayerAction::OpticalDisc { drive_root } => {
                if let Some(child) =
                    crate::video_player::open_optical_disc_player(drive_root, self.session_volume)
                {
                    if matches!(
                        self.media_preview.as_ref(),
                        Some(crate::ui::components::media_preview::MediaPreview::Video(_))
                    ) {
                        self.destroy_media_preview();
                    }
                    self.video_player_process = Some(child);
                    true
                } else {
                    self.notifications
                        .push(crate::application::AppNotification::error(
                            rust_i18n::t!("video.optical_launch_failed").to_string(),
                        ));
                    false
                }
            }
            PendingVideoPlayerAction::Preview { path, tab_id } => {
                let request_is_current = self.tab_manager.active().id == tab_id
                    && self
                        .selected_file
                        .as_ref()
                        .is_some_and(|selected| selected_paths_match(&selected.path, &path));
                if !request_is_current {
                    return false;
                }

                super::preview_lifecycle::replace_video_preview(
                    &mut self.media_preview,
                    &mut self.media_preview_owner_tab_id,
                    path,
                    tab_id,
                    self.session_volume,
                );

                self.update_video_visibility();
                true
            }
        }
    }

    fn complete_video_player_close_transition(
        &mut self,
        result: crate::video_player::PlayerCloseResult,
    ) -> bool {
        self.video_player_close_in_progress = false;
        match result {
            crate::video_player::PlayerCloseResult::Closed => {
                self.reload_session_volume_from_db();
                self.execute_pending_video_player_action()
            }
            crate::video_player::PlayerCloseResult::Failed(child) => {
                self.video_player_process = Some(child);
                self.pending_video_player_action = None;
                false
            }
        }
    }

    fn queue_video_player_action(&mut self, action: PendingVideoPlayerAction) -> bool {
        self.pending_video_player_action = Some(action);
        if self.video_player_close_in_progress {
            return true;
        }

        let Some(child) = self.video_player_process.take() else {
            return self.execute_pending_video_player_action();
        };

        let child_slot = std::sync::Arc::new(std::sync::Mutex::new(Some(child)));
        let worker_child_slot = std::sync::Arc::clone(&child_slot);
        let close_sender = self.video_player_close_sender.clone();
        let ctx = self.ui_ctx.clone();
        self.video_player_close_in_progress = true;

        let spawn_result = std::thread::Builder::new()
            .name("video-player-close".to_string())
            .spawn(move || {
                let child = worker_child_slot
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .take();
                let result = child
                    .map(crate::video_player::close_player_process)
                    .unwrap_or(crate::video_player::PlayerCloseResult::Closed);
                let _ = close_sender.send(result);
                ctx.request_repaint();
            });

        if let Err(error) = spawn_result {
            log::error!("[VIDEO-PLAYER] Failed to start close worker: {error}");
            if let Some(child) = child_slot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take()
            {
                let result = crate::video_player::close_player_process(child);
                return self.complete_video_player_close_transition(result);
            }
            self.video_player_close_in_progress = false;
            return false;
        }

        true
    }

    /// Close the standalone player synchronously during application shutdown.
    pub fn kill_video_player_process(&mut self) {
        self.pending_video_player_action = None;
        if self.video_player_close_in_progress {
            if let Ok(result) = self.video_player_close_receiver.recv() {
                let _ = self.complete_video_player_close_transition(result);
            } else {
                self.video_player_close_in_progress = false;
            }
        }
        if let Some(child) = self.video_player_process.take() {
            log::debug!("[VIDEO-PLAYER] Closing standalone video player process");
            if let crate::video_player::PlayerCloseResult::Failed(child) =
                crate::video_player::close_player_process(child)
            {
                self.video_player_process = Some(child);
            }
        }
        self.reload_session_volume_from_db();
    }

    /// Reap the standalone video player process if it has exited naturally.
    /// Called periodically from the update loop to detect when the user closes the player window.
    /// When the player exits, reloads volume from the database so that volume changes
    /// made in the standalone player are reflected in the main app.
    pub fn reap_video_player_process(&mut self) {
        if self.video_player_close_in_progress {
            if let Ok(result) = self.video_player_close_receiver.try_recv() {
                let _ = self.complete_video_player_close_transition(result);
            }
        }

        if let Some(child) = &mut self.video_player_process {
            match child.try_wait() {
                Ok(Some(_status)) => {
                    log::debug!("[VIDEO-PLAYER] Standalone player exited");
                    self.video_player_process = None;

                    // The standalone player persists volume changes to the database.
                    // Reload session_volume so the next video opens at the correct level.
                    self.reload_session_volume_from_db();
                }
                Ok(None) => {} // Still running
                Err(e) => {
                    log::warn!("[VIDEO-PLAYER] Error checking player status: {}", e);
                }
            }
        }
    }

    /// Teardown media preview resources immediately (MPV buffers, thread, HWND).
    pub fn destroy_media_preview(&mut self) {
        if let Some(mut preview) = self.media_preview.take() {
            preview.shutdown();
        }
        self.media_preview_owner_tab_id = None;
        self.ui_ctx.request_repaint();
        // Memory maintenance is handled by the periodic 2s check in the update loop.
        // Running it synchronously here caused ~880ms UI stalls: MPV shutdown releases
        // large decoder buffers, and the immediate cache trim amplifies OS working-set
        // pressure, causing page faults on the very next render frame.
    }

    /// Starts media playback in the preview panel using the same flow as clicking
    /// the play overlay in the details panel.
    pub fn request_video_preview_playback(&mut self, path: std::path::PathBuf) {
        let tab_id = self.tab_manager.active().id;
        let _ = self.queue_video_player_action(PendingVideoPlayerAction::Preview { path, tab_id });
    }

    fn selected_standalone_media_path(&self) -> Option<std::path::PathBuf> {
        let selected = self.selected_file.as_ref()?;
        if selected.is_dir {
            return None;
        }

        if let Some(status) = ts_preview::classify(&self.ui_ctx, selected) {
            return (status == TsStatus::Video).then(|| selected.path.clone());
        }

        let ext = selected
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_owned();

        let is_video = crate::infrastructure::windows::is_video_extension(&ext);
        let is_audio = crate::infrastructure::windows::is_audio_extension(&ext);
        if !is_video && !is_audio {
            return None;
        }

        let path = selected.path.clone();
        if crate::domain::file_entry::is_path_inside_archive(&path) {
            return None;
        }

        Some(path)
    }

    pub(crate) fn should_show_secondary_toolbar_media_play_button(&self) -> bool {
        self.selected_standalone_media_path().is_some()
    }

    pub fn open_selected_media_in_standalone_player(&mut self) -> bool {
        let Some(path) = self.selected_standalone_media_path() else {
            return false;
        };

        self.queue_standalone_video_player(path, 0.0, None)
    }

    pub fn queue_standalone_video_player(
        &mut self,
        path: std::path::PathBuf,
        position: f64,
        volume_override: Option<f32>,
    ) -> bool {
        self.queue_video_player_action(PendingVideoPlayerAction::StandaloneFile {
            path,
            position,
            volume_override,
        })
    }

    pub fn open_optical_disc_in_standalone_player(
        &mut self,
        drive_root: std::path::PathBuf,
    ) -> bool {
        if !crate::video_player::validate_optical_disc_player_source(&drive_root) {
            self.notifications
                .push(crate::application::AppNotification::error(
                    rust_i18n::t!("video.optical_launch_failed").to_string(),
                ));
            return false;
        }
        self.queue_video_player_action(PendingVideoPlayerAction::OpticalDisc { drive_root })
    }

    fn selected_preview_overlay_action(&self) -> SelectedPreviewOverlayAction {
        let Some(selected) = self.selected_file.as_ref() else {
            return SelectedPreviewOverlayAction::None;
        };

        if selected.is_dir {
            return SelectedPreviewOverlayAction::None;
        }

        if let Some(status) = ts_preview::classify(&self.ui_ctx, selected) {
            return match status {
                TsStatus::Video => SelectedPreviewOverlayAction::PlayMedia(selected.path.clone()),
                TsStatus::Text => SelectedPreviewOverlayAction::OpenText(selected.path.clone()),
                TsStatus::Loading => SelectedPreviewOverlayAction::WaitForSignature,
                TsStatus::Unavailable => SelectedPreviewOverlayAction::None,
            };
        }

        let ext = selected
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_owned();
        let is_video = crate::infrastructure::windows::is_video_extension(&ext);
        let is_audio = crate::infrastructure::windows::is_audio_extension(&ext);
        let is_pdf = ext.eq_ignore_ascii_case("pdf");
        let is_docx = crate::docx_viewer::is_docx_extension(&ext);
        let is_xlsx = crate::xlsx_viewer::is_xlsx_extension(&ext);
        let is_image = crate::infrastructure::windows::is_image_extension(&ext);
        let is_text = crate::text_viewer::is_text_extension(&ext);

        if !is_video && !is_audio && !is_pdf && !is_docx && !is_xlsx && !is_image && !is_text {
            return SelectedPreviewOverlayAction::None;
        }

        let path = selected.path.clone();
        if crate::domain::file_entry::is_path_inside_archive(&path) {
            return SelectedPreviewOverlayAction::BlockedInArchive;
        }

        if is_video || is_audio {
            SelectedPreviewOverlayAction::PlayMedia(path)
        } else if is_pdf {
            SelectedPreviewOverlayAction::OpenPdf(path)
        } else if is_docx {
            SelectedPreviewOverlayAction::OpenDocx(path)
        } else if is_xlsx {
            SelectedPreviewOverlayAction::OpenXlsx(path)
        } else if is_image {
            SelectedPreviewOverlayAction::OpenImage(path)
        } else {
            SelectedPreviewOverlayAction::OpenText(path)
        }
    }

    pub(crate) fn can_open_selected_preview(&self) -> bool {
        !matches!(
            self.selected_preview_overlay_action(),
            SelectedPreviewOverlayAction::None | SelectedPreviewOverlayAction::BlockedInArchive
        )
    }

    pub(crate) fn should_consume_space_for_selected_preview_overlay_action(&self) -> bool {
        !matches!(
            self.selected_preview_overlay_action(),
            SelectedPreviewOverlayAction::None
        )
    }

    /// Triggers the same action exposed by the preview overlays
    /// (video play / image viewer / PDF viewer) for the currently selected file.
    /// Returns true when an action was triggered.
    pub fn trigger_selected_preview_overlay_action(&mut self) -> bool {
        match self.selected_preview_overlay_action() {
            SelectedPreviewOverlayAction::WaitForSignature => {
                if let Some(file) = &self.selected_file {
                    ts_preview::defer_open(&self.ui_ctx, file);
                }
                true
            }
            SelectedPreviewOverlayAction::PlayMedia(path) => {
                self.queue_standalone_video_player(path, 0.0, None)
            }
            SelectedPreviewOverlayAction::OpenPdf(path) => {
                crate::pdf_viewer::open_pdf_viewer(path);
                true
            }
            SelectedPreviewOverlayAction::OpenDocx(path) => {
                crate::docx_viewer::open_docx_viewer(path);
                true
            }
            SelectedPreviewOverlayAction::OpenXlsx(path) => {
                crate::xlsx_viewer::open_xlsx_viewer(path);
                true
            }
            SelectedPreviewOverlayAction::OpenImage(path) => {
                crate::image_viewer::open_image_viewer(path);
                true
            }
            SelectedPreviewOverlayAction::OpenText(path) => {
                crate::text_viewer::open_text_viewer(path);
                true
            }
            SelectedPreviewOverlayAction::BlockedInArchive | SelectedPreviewOverlayAction::None => {
                false
            }
        }
    }

    pub fn update_selected_thumbnail(&mut self) {
        // Only the owner tab's selection can close its embedded player.
        self.close_embedded_preview_for_selection_change();

        self.selected_thumbnail = None;
        self.selected_gif = None;

        if self.selected_file.is_some() {
            self.defer_preview_work_after_selection = true;
            self.update_video_visibility();
            self.ui_ctx.request_repaint();
            return;
        }

        self.defer_preview_work_after_selection = false;

        self.gif_manager.unload_all();

        // CRITICAL: Sync visibility whenever selection changes
        self.update_video_visibility();
    }

    pub fn needs_selected_preview_preparation(&self) -> bool {
        self.selected_file.is_some()
            && self.selected_thumbnail.is_none()
            && self.selected_gif.is_none()
            && !self.defer_preview_work_after_selection
    }

    pub fn prepare_selected_preview_for_file(&mut self, file: &FileEntry) {
        if self
            .selected_file
            .as_ref()
            .is_none_or(|selected| selected.path != file.path)
        {
            return;
        }

        let path = file.path.clone();
        self.ensure_detail_panel_thumbnail_for_file(file);

        if crate::domain::thumbnail::detail_preview_size(&path)
            == crate::domain::thumbnail::DETAIL_PREVIEW_GIF_SIZE
        {
            use crate::ui::components::media_preview::GifPlayer;
            self.gif_manager.unload_except(Some(&path));
            let needs_player = self
                .selected_gif
                .as_ref()
                .is_none_or(|player| player.path != path);
            if needs_player {
                let data = self.gif_manager.request_load(&path);
                self.selected_gif = Some(GifPlayer::new(path.clone(), data));
            }
        } else {
            self.selected_gif = None;
            self.gif_manager.unload_all();
        }

        self.update_video_visibility();
    }

    /// Selects a file/folder by full path in the current `items` snapshot.
    /// Returns `true` when found and selected.
    pub fn select_item_by_path(&mut self, target_path: &std::path::Path) -> bool {
        let target = self.items.iter().enumerate().find_map(|(idx, item)| {
            if item.path == target_path {
                Some((idx, item.clone()))
            } else {
                None
            }
        });

        let Some((idx, item)) = target else {
            return false;
        };

        self.selected_item = Some(idx);
        self.selected_file = Some(item.clone());
        self.multi_selection.clear();
        self.multi_selection.insert(item.path.clone());
        self.selection_anchor = Some(idx);
        self.scroll_to_selected = true;
        self.update_selected_thumbnail();

        true
    }

    /// Selects every item in the current loaded folder/item snapshot.
    pub fn select_all_current_items(&mut self) -> bool {
        if self.items.is_empty() {
            return false;
        }

        let previous_selected_path = self.selected_file.as_ref().map(|item| item.path.clone());
        self.multi_selection.clear();
        self.multi_selection.reserve(self.items.len());

        for item in self.items.iter() {
            self.multi_selection.insert(item.path.clone());
        }

        let focus_index = self
            .selected_file
            .as_ref()
            .and_then(|selected| {
                self.items
                    .iter()
                    .position(|item| item.path == selected.path)
            })
            .or_else(|| self.selected_item.filter(|idx| *idx < self.items.len()))
            .unwrap_or(0);
        let focused_item = self.items[focus_index].clone();
        let focused_path = focused_item.path.clone();

        self.selected_item = Some(focus_index);
        self.selected_file = Some(focused_item);
        self.selection_anchor = Some(focus_index);
        self.rectangle_selection_state = None;

        if previous_selected_path.as_ref() != Some(&focused_path) {
            self.update_selected_thumbnail();
        }

        true
    }

    /// Inverts selection for the currently visible items without changing the
    /// active search or filters.
    pub fn invert_current_items_selection(&mut self) -> bool {
        if self.items.is_empty() {
            return false;
        }

        let inverted_selection = inverted_visible_selection(
            self.items.iter().map(|item| &item.path),
            &self.multi_selection,
        );
        if inverted_selection.is_empty() {
            self.clear_file_view_selection();
            return true;
        }

        let previous_selected_path = self.selected_file.as_ref().map(|item| item.path.clone());
        let focus_index = self
            .items
            .iter()
            .position(|item| inverted_selection.contains(&item.path))
            .expect("an inverted non-empty selection has a visible focus item");
        let focused_item = self.items[focus_index].clone();
        let focused_path = focused_item.path.clone();

        self.multi_selection = inverted_selection;
        self.selected_item = Some(focus_index);
        self.selected_file = Some(focused_item);
        self.selection_anchor = Some(focus_index);
        self.rectangle_selection_state = None;
        self.scroll_to_selected = true;

        if previous_selected_path.as_ref() != Some(&focused_path) {
            self.update_selected_thumbnail();
        }
        self.ui_ctx.request_repaint();
        true
    }

    /// Clears the current selection, persistent thumbnail, metadata and search.
    /// Useful during navigation between folders.
    /// Only closes embedded playback owned by the current tab.
    pub fn reset_selection_and_search(&mut self) {
        self.selected_item = None;
        self.selected_file = None;
        self.selected_thumbnail = None;
        self.selected_metadata = None;
        self.search_query.clear();
        self.multi_selection.clear();
        self.rectangle_selection_state = None;
        self.context_menu.target_paths.clear();
        self.renaming_state = None;
        self.selected_gif = None;
        self.scroll_offset_y = 0.0;
        self.scroll_offset_x = 0.0;

        // Reset also drops all active GIF previews
        self.gif_manager.unload_all();

        self.close_embedded_preview_for_selection_change();

        // CRITICAL: Sync visibility whenever selection is reset
        self.update_video_visibility();
    }

    /// Control player visibility based on current tab ownership.
    /// Shows video only when current tab is the owner, hides otherwise.
    /// Audio continues playing when hidden (video only hidden visually).
    /// This NEVER pauses, stops, or clears the media - just visual hide/show.
    pub fn update_video_visibility(&mut self) {
        let panel_visible = self.preview_panel_visible();
        if let Some(crate::ui::components::media_preview::MediaPreview::Video(player)) =
            &mut self.media_preview
        {
            let active_tab_id = self.tab_manager.active().id;
            let is_owner = self.media_preview_owner_tab_id == Some(active_tab_id);

            // Should be visible ONLY if:
            // 1. Current tab is the owner
            // 2. Preview panel is showing
            // 3. Selection matches the video path
            let selected_path_matches = self
                .selected_file
                .as_ref()
                .is_some_and(|f| f.path == player.path);

            let visible = is_owner && panel_visible && selected_path_matches;

            player.set_visibility(visible);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{inverted_visible_selection, selected_path_is_in_miller_ancestor};
    use crate::ui::cache::FxHashSet;
    use std::path::{Path, PathBuf};

    #[test]
    fn identifies_only_items_from_miller_ancestor_directories() {
        let current = Path::new(r"C:\A\B");

        assert!(selected_path_is_in_miller_ancestor(
            current,
            Path::new(r"C:\A\video.mp4")
        ));
        assert!(selected_path_is_in_miller_ancestor(
            current,
            Path::new(r"C:\root-video.mp4")
        ));
        assert!(!selected_path_is_in_miller_ancestor(
            current,
            Path::new(r"C:\A\B\video.mp4")
        ));
        assert!(!selected_path_is_in_miller_ancestor(
            current,
            Path::new(r"C:\A\Other\video.mp4")
        ));
    }

    #[test]
    fn inverts_only_visible_paths_and_drops_selection_outside_the_listing() {
        let visible = [PathBuf::from("first.txt"), PathBuf::from("second.txt")];
        let selected: FxHashSet<_> = [PathBuf::from("first.txt"), PathBuf::from("outside.txt")]
            .into_iter()
            .collect();

        assert_eq!(
            inverted_visible_selection(visible.iter(), &selected),
            [PathBuf::from("second.txt")].into_iter().collect()
        );
    }

    #[test]
    fn inverting_a_full_visible_selection_returns_no_selected_paths() {
        let visible = [PathBuf::from("first.txt"), PathBuf::from("second.txt")];
        let selected: FxHashSet<_> = visible.iter().cloned().collect();

        assert!(inverted_visible_selection(visible.iter(), &selected).is_empty());
    }
}
