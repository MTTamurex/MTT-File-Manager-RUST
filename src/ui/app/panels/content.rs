use super::panel_tab_bar::{render_panel_tab_bar, PanelTabAction};
use crate::app::dual_panel::ActivePanel;
use crate::app::ImageViewerApp;
use crate::domain::file_entry::{FileEntry, SyncStatus};
use crate::domain::special_paths::{COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID};
use crate::infrastructure::windows as windows_infra;
use crate::ui::components::tag_chips;
use eframe::egui;
use rust_i18n::t;
use std::cell::RefCell;
use std::path::{Path, PathBuf};

mod loading_state;
mod panel_focus;

// M-12: Per-frame cache for "current folder" FileEntry (when no file is selected).
// Keyed by (current_path, modified_hint, created_hint, drive_info_epoch);
// invalidated on navigation, folder update, or drive volume-info refresh.
thread_local! {
    #[allow(clippy::type_complexity)]
    static FOLDER_ENTRY_CACHE: RefCell<Option<(String, u64, u64, u64, FileEntry)>> = const { RefCell::new(None) };
}

/// `overlay`: where the auto-hidden panel opens over the content, when it is
/// not pinned.
pub(super) fn render_preview_panel_layout(
    app: &mut ImageViewerApp,
    root_ui: &mut egui::Ui,
    frame: &eframe::Frame,
    overlay: Option<egui::Rect>,
) {
    let visible = app.show_preview_panel || overlay.is_some();
    app.sync_metadata_selection(visible);
    if !visible {
        observe_panel_folder_size(&mut app.folder_size_state, None, None, false, false, false);
    }
    if visible {
        let multi_selection_size = app.selected_size_summary();
        if multi_selection_size.pending_folders > 0 {
            root_ui
                .ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        let dark_mode = root_ui.visuals().dark_mode;
        let ctx = root_ui.ctx().clone();
        let defer_preview_work = app.defer_preview_work_after_selection;
        if defer_preview_work {
            app.defer_preview_work_after_selection = false;
            ctx.request_repaint();
        }

        // M-2: Only call refresh_selected_metadata when the selection actually changed.
        // The function has its own early-return for same-path, but this skips the call
        // entirely (avoiding closure + field reads) on the common no-change frame.
        let needs_metadata_refresh = match (&app.selected_file, &app.last_metadata_path) {
            (Some(f), _) if f.is_dir => false,
            (Some(f), Some(p)) => f.path != *p,
            (Some(_), None) => true, // watcher cleared last_metadata_path to force re-fetch
            (None, _) => false,
        };
        if !defer_preview_work && needs_metadata_refresh {
            app.refresh_selected_metadata();
        }

        // Clamp width to valid range BEFORE using it
        let target_width = app
            .layout
            .sidebar_right_width
            .clamp(super::RIGHT_SIDEBAR_MIN, super::RIGHT_SIDEBAR_MAX);

        let fill = crate::ui::theme::palette::surface(
            root_ui.ctx(),
            if dark_mode {
                egui::Color32::from_rgb(45, 45, 45)
            } else {
                egui::Color32::WHITE
            },
        );
        let panel_frame = egui::Frame {
            fill: if overlay.is_some() {
                crate::ui::theme::effects::overlay(root_ui.ctx(), fill)
            } else {
                crate::ui::theme::effects::bar(root_ui.ctx(), fill)
            },
            inner_margin: egui::Margin {
                left: 12,
                right: 12,
                top: 8,
                bottom: 8,
            },
            ..Default::default()
        };
        let contents = |ui: &mut egui::Ui| {
            use crate::ui::preview_panel::{render_preview_panel, PreviewPanelAction};

            egui::ScrollArea::vertical()
                .id_salt("preview_scroll")
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width());

                    let effective_file = calculate_effective_file(app);
                    if effective_file.is_none() {
                        observe_panel_folder_size(
                            &mut app.folder_size_state,
                            None,
                            None,
                            false,
                            false,
                            false,
                        );
                    }

                    if let Some(file) = effective_file {
                        if !defer_preview_work {
                            app.prepare_selected_preview_for_file(&file);
                        }

                        let tab_id = app.tab_manager.active().id;
                        let selected_metadata =
                            app.selected_metadata.as_ref().and_then(|(p, meta)| {
                                if p == &file.path {
                                    Some(meta)
                                } else {
                                    None
                                }
                            });

                        // Detect tag view for custom preview behavior
                        let is_tag_view = crate::domain::special_paths::tag_id_from_view_path(
                            &file.path.to_string_lossy(),
                        )
                        .is_some();
                        let tag_id = if is_tag_view {
                            crate::domain::special_paths::tag_id_from_view_path(
                                &file.path.to_string_lossy(),
                            )
                        } else {
                            None
                        };

                        // Tag and search views list items of many folders.
                        let is_listing_view = is_tag_view
                            || crate::domain::special_paths::is_search_view_path(
                                &file.path.to_string_lossy(),
                            );
                        let show_folder_totals = file.is_dir
                            && file.drive_info.is_none()
                            && !is_listing_view
                            && file.name != COMPUTER_VIEW_ID
                            && file.name != RECYCLE_BIN_VIEW_ID
                            && !file.is_archive()
                            && !crate::domain::file_entry::is_path_inside_archive(file.path());
                        let (folder_summary, is_folder_size_loading, is_folder_size_failed) =
                            if !show_folder_totals {
                                (None, false, false)
                            } else if !crate::infrastructure::folder_size_policy::sizes_available(
                                &file.path,
                            ) {
                                // Folder sizes are off on this drive: shown as unavailable.
                                (None, false, true)
                            } else {
                                let (summary, loading) =
                                    app.folder_size_state.summary_for_panel_render(&file.path);
                                let now = std::time::Instant::now();
                                if summary.is_some_and(|s| s.has_counts()) && !loading {
                                    let busy = app.is_loading_folder
                                        || app.thumbnail_scroll_is_settling()
                                        || app.file_operation_state.file_ops_in_progress
                                            > app.folder_size_state.delete_activity.active_count();
                                    app.folder_size_state
                                        .refresh_visible_panel(&file.path, now, busy);
                                }
                                if let Some(delay) =
                                    app.folder_size_state.panel_wake_delay(&file.path, now)
                                {
                                    ctx.request_repaint_after(delay);
                                }
                                let failed =
                                    app.folder_size_state.is_failure_shown(&file.path, now);
                                (
                                    summary,
                                    loading,
                                    failed
                                        && !app
                                            .folder_size_state
                                            .panel_stale_cache
                                            .contains(&file.path),
                                )
                            };
                        let suspended = app.folder_size_state.delete_activity.affects(&file.path);
                        observe_panel_folder_size(
                            &mut app.folder_size_state,
                            show_folder_totals.then_some(file.path.as_path()),
                            folder_summary,
                            is_folder_size_loading,
                            is_folder_size_failed,
                            suspended,
                        );

                        // Tag view specific info (color, folder/file counts)
                        let tag_color = tag_id
                            .and_then(|id| app.tag_definitions.get(&id))
                            .map(|tag| tag.color.to_color32());
                        let (tag_folder_count, tag_file_count) = if is_listing_view {
                            let mut folders = 0usize;
                            let mut files = 0usize;
                            for entry in app.all_items.iter() {
                                if entry.is_dir {
                                    folders += 1;
                                } else {
                                    files += 1;
                                }
                            }
                            (Some(folders), Some(files))
                        } else {
                            (None, None)
                        };

                        let is_owner = app.media_preview_owner_tab_id == Some(tab_id);

                        let can_hash_file = crate::app::file_hash::can_hash_file(&file);
                        if can_hash_file {
                            if app.last_file_hash_selection.as_ref() != Some(&file.path) {
                                app.selected_file_hash = None;
                                app.last_file_hash_selection = Some(file.path.clone());
                            }
                        } else {
                            app.selected_file_hash = None;
                            app.last_file_hash_selection = None;
                        }

                        let file_hash_status = if can_hash_file {
                            let status = crate::app::file_hash::file_hash_status(&file);
                            crate::app::file_hash::selected_hash_result(
                                &app.selected_file_hash,
                                &file.path,
                                status,
                            )
                        } else {
                            None
                        };
                        let is_file_hash_loading = app.file_hash_loading.contains(&file.path);

                        // This PC details panel: aggregated fixed-drive storage
                        // (used, total) from the background-refreshed cache.
                        let computer_storage = if app.navigation_state.is_computer_view {
                            app.drive_state.local_storage_totals()
                        } else {
                            None
                        };

                        // Resolution guard for preview panel: accept textures that are
                        // large enough for the detail panel, OR that are the best available
                        // when we've already attempted the required quality bucket (some
                        // video thumbnails can't be extracted at higher resolutions).
                        let preview_min_size =
                            crate::domain::thumbnail::detail_preview_size(&file.path);
                        let required_preview_bucket =
                            crate::workers::thumbnail::processing::get_bucket_size(
                                app.effective_thumbnail_request_size_px(preview_min_size),
                            );
                        let attempted_bucket =
                            app.cache_manager.attempted_thumbnail_bucket_for(&file.path);
                        let texture_cache_peek = app
                            .cache_manager
                            .texture_cache
                            .peek(&file.path)
                            .cloned()
                            .filter(|tex| {
                                let s = tex.size();
                                let large_enough = s[0].max(s[1]) as u32 >= preview_min_size;
                                let best_effort = attempted_bucket
                                    .is_some_and(|bucket| bucket >= required_preview_bucket);
                                large_enough || best_effort
                            });

                        let item_tags = if app.multi_selection.len() > 1 {
                            Vec::new()
                        } else {
                            tag_chips::for_item(
                                &file,
                                &app.tag_assignments_normalized,
                                &app.tag_definitions,
                            )
                        };
                        let action = render_preview_panel(
                            ui,
                            &file,
                            &item_tags,
                            app.multi_selection.len(),
                            multi_selection_size,
                            app.selected_thumbnail.as_ref(),
                            app.selected_gif.as_mut(),
                            app.media_preview.as_mut(), // Always pass mut if it exists, visibility is controlled by HWND
                            selected_metadata,
                            texture_cache_peek,
                            app.metadata_loading.contains(&file.path),
                            folder_summary,
                            is_folder_size_loading,
                            is_folder_size_failed,
                            suspended,
                            &mut app.live_file_size_cache,
                            &mut app.live_file_size_loading,
                            &app.live_file_size_req_sender,
                            file_hash_status,
                            is_file_hash_loading,
                            app.navigation_state.is_recycle_bin_view,
                            &mut app.item_icon_loader,
                            &mut app.svg_icon_manager,
                            Some(frame),
                            is_owner,
                            app.cache_manager.is_failed(&file.path),
                            tag_color,
                            tag_folder_count,
                            tag_file_count,
                            computer_storage,
                        );

                        if let Some(act) = action {
                            match act {
                                PreviewPanelAction::RequestPlay(path) => {
                                    app.request_video_preview_playback(path);
                                }
                                PreviewPanelAction::CalculateFileHash(path) => {
                                    app.enqueue_file_hash_for_selected(path);
                                }
                                PreviewPanelAction::AnalyzeDrive(letter) => {
                                    app.open_disk_analysis(letter);
                                }
                                PreviewPanelAction::DetachVideo {
                                    path,
                                    position,
                                    volume,
                                } => {
                                    // Replace any standalone player without blocking the UI.
                                    // The preview is destroyed only after spawn succeeds.
                                    let _ = app.queue_standalone_video_player(
                                        path,
                                        position,
                                        Some(volume),
                                    );
                                }
                                PreviewPanelAction::RefreshThumbnail(path) => {
                                    // Check if it's a folder or a file
                                    let is_folder = app
                                        .selected_file
                                        .as_ref()
                                        .map(|f| f.is_dir && !f.is_archive())
                                        .unwrap_or(false);

                                    if is_folder {
                                        // Handle folder preview refresh
                                        log::debug!(
                                            "[REFRESH FOLDER PREVIEW] Starting refresh for: {:?}",
                                            path
                                        );
                                        // Clear folder preview cache
                                        app.cache_manager.invalidate_folder_preview(&path);
                                        log::debug!(
                                            "[REFRESH FOLDER PREVIEW] Folder preview cache cleared"
                                        );
                                        app.cache_manager.finish_folder_preview_loading(&path);
                                        log::debug!(
                                            "[REFRESH FOLDER PREVIEW] Loading state cleared"
                                        );
                                        // Re-request folder preview
                                        app.request_folder_preview_load(path.clone());
                                        log::debug!(
                                            "[REFRESH FOLDER PREVIEW] Request sent for: {:?}",
                                            path
                                        );
                                        app.notifications.push(
                                            crate::application::AppNotification::info(
                                                rust_i18n::t!("panels.refreshing_preview")
                                                    .to_string(),
                                            ),
                                        );
                                    } else {
                                        // Handle file thumbnail refresh (existing logic)
                                        log::debug!(
                                            "[REFRESH THUMBNAIL] Starting refresh for: {:?}",
                                            path
                                        );
                                        // Clear all caches before retrying. This is synchronous on purpose:
                                        // a manual refresh must not race the worker and re-use the old SQLite blob.
                                        app.disk_cache.remove_cache_for_path(&path);
                                        log::debug!("[REFRESH THUMBNAIL] Disk cache cleared");
                                        // The previous result can already be in the channel
                                        // even when the queue and loading set look empty.
                                        app.bump_thumbnail_request_epoch(&path);
                                        app.thumbnail_queue
                                            .remove_paths(std::slice::from_ref(&path));
                                        crate::workers::thumbnail::remove_from_unsafe_registry(
                                            &path,
                                        );
                                        app.cache_manager.texture_cache.pop(&path);
                                        app.selected_thumbnail = None;
                                        app.cache_manager.failed_thumbnails.pop(&path);
                                        app.cache_manager.forget_attempted_thumbnail_bucket(&path);
                                        app.cache_manager.forget_thumbnail_request_cooldown(&path);
                                        log::debug!("[REFRESH THUMBNAIL] Texture cache cleared");
                                        app.cache_manager.finish_pending_upload(&path);
                                        app.pending_thumbnails.retain(|thumb| thumb.path != path);
                                        // CRITICAL: Also clear RAM cache (rgba_data_cache) or
                                        // request_thumbnail_load will return early without re-extracting
                                        app.cache_manager.pop_rgba_data(&path);
                                        log::debug!("[REFRESH THUMBNAIL] RGBA cache cleared");
                                        // Clear failure cache so it will be retried
                                        crate::workers::thumbnail::clear_failure_cache(&path);
                                        log::debug!("[REFRESH THUMBNAIL] Failure cache cleared");
                                        app.cache_manager.loading_set.insert(path.clone());
                                        app.request_thumbnail_load_with_modified(
                                            path.clone(),
                                            512,
                                            0,
                                        );
                                        log::debug!(
                                            "[REFRESH THUMBNAIL] Request sent to worker for: {:?}",
                                            path
                                        );
                                        app.notifications.push(
                                            crate::application::AppNotification::info(
                                                rust_i18n::t!("panels.refreshing_thumbnail")
                                                    .to_string(),
                                            ),
                                        );
                                    }
                                }
                                PreviewPanelAction::CalculateFolderSize(path) => {
                                    // Prevent CalculateFolderSize for virtual tag view paths (::tag::)
                                    let is_tag_path =
                                        crate::domain::special_paths::tag_id_from_view_path(
                                            &path.to_string_lossy(),
                                        )
                                        .is_some();
                                    if !is_tag_path {
                                        // Wait for navigation and scrolling, not thumbnail
                                        // queues: deferred uploads can remain pending
                                        // indefinitely even when the UI is idle.
                                        let ui_busy = should_defer_folder_size_walk(
                                            app.is_loading_folder,
                                            app.thumbnail_scroll_is_settling(),
                                        );
                                        if ui_busy {
                                            app.folder_size_state
                                                .panel_wait_trace
                                                .note_block(&path, "ui_busy");
                                            // egui may sleep once scrolling stops; ensure
                                            // the deferred action is evaluated again.
                                            ctx.request_repaint_after(
                                                std::time::Duration::from_millis(100),
                                            );
                                        } else {
                                            app.folder_size_state.request_panel_refresh(
                                                path,
                                                std::time::Instant::now(),
                                            );
                                        }
                                    }
                                }
                                PreviewPanelAction::VolumeChanged(vol) => {
                                    app.session_volume = vol;
                                }
                                PreviewPanelAction::NavigateTo(target) => {
                                    app.navigate_to(&target.to_string_lossy());
                                }
                            }
                        }
                    } else {
                        ui.vertical_centered(|ui| {
                            ui.add_space(100.0);
                            ui.label(rust_i18n::t!("panels.no_selection"));
                            ui.label(rust_i18n::t!("panels.select_hint"));
                        });
                    }
                });
        };
        match overlay {
            Some(rect) => super::autohide::show_overlay(
                root_ui,
                "preview_panel_overlay",
                super::autohide::OverlaySide::Right,
                rect,
                panel_frame,
                contents,
            ),
            // exact_size + resizable(false) force the width from app state;
            // the manual drag handles resize it.
            None => {
                egui::Panel::right("preview_panel")
                    .exact_size(target_width)
                    .resizable(false)
                    .frame(panel_frame)
                    .show(root_ui, contents);
            }
        }
    }
}

fn calculate_effective_file(app: &ImageViewerApp) -> Option<FileEntry> {
    // PERF FIX (M-1): Return a reference-based approach — clone only when the
    // selected file actually changed since last frame. For the common case
    // (same file selected across frames), we reuse the cached entry.
    if let Some(ref file) = app.selected_file {
        // PERFORMANCE FIX: NEVER call path.exists() in render loop!
        // On HDD with video playing, this causes I/O spikes every frame.
        // File existence is validated on:
        // 1. Selection (when user clicks)
        // 2. File system watcher events (auto-refresh)
        // Trust the cached state - it's updated by the file watcher.
        Some(file.clone())
    } else if app.navigation_state.is_recycle_bin_view {
        Some(FileEntry {
            path: PathBuf::from(RECYCLE_BIN_VIEW_ID),
            name: RECYCLE_BIN_VIEW_ID.to_string(),
            is_dir: true,
            size: 0,
            modified: 0,
            created: None,
            folder_cover: None,
            drive_info: None,
            sync_status: SyncStatus::None,
            is_hidden: false,
            recycle_bin: None,
        })
    } else if app.navigation_state.is_computer_view {
        // "Este Computador" - show drive count info
        Some(FileEntry {
            path: PathBuf::from(COMPUTER_VIEW_ID),
            name: COMPUTER_VIEW_ID.to_string(),
            is_dir: true,
            size: app.drive_state.disks.len() as u64, // Store drive count in size field
            modified: 0,
            created: None,
            folder_cover: None,
            drive_info: None,
            sync_status: SyncStatus::None,
            is_hidden: false,
            recycle_bin: None,
        })
    } else if let Some(tag_name) =
        app.virtual_view_display_name_for_path(&app.navigation_state.current_path)
    {
        Some(FileEntry {
            path: PathBuf::from(&app.navigation_state.current_path),
            name: tag_name,
            is_dir: true,
            size: app.total_items as u64,
            modified: 0,
            created: None,
            folder_cover: None,
            drive_info: None,
            sync_status: SyncStatus::None,
            is_hidden: false,
            recycle_bin: None,
        })
    } else {
        // M-12: Check cache before rebuilding the folder entry every frame.
        let mod_hint = app
            .current_folder_modified_hint
            .as_ref()
            .and_then(|(hp, m)| {
                if hp.to_string_lossy() == app.navigation_state.current_path.as_str() && *m > 0 {
                    Some(*m)
                } else {
                    None
                }
            })
            .unwrap_or(0u64);
        let created_hint = app
            .current_folder_created_hint
            .as_ref()
            .and_then(|(hp, created)| {
                if hp.to_string_lossy() == app.navigation_state.current_path.as_str()
                    && *created > 0
                {
                    Some(*created)
                } else {
                    None
                }
            })
            .unwrap_or(0u64);
        let cache_hit = FOLDER_ENTRY_CACHE.with(|c| {
            c.borrow().as_ref().and_then(|(cp, cm, cc, di, e)| {
                if cp == &app.navigation_state.current_path
                    && *cm == mod_hint
                    && *cc == created_hint
                    && *di == app.drive_state.drive_info_cache_epoch
                {
                    Some(e.clone())
                } else {
                    None
                }
            })
        });
        if let Some(entry) = cache_hit {
            return Some(entry);
        }
        let path = std::path::PathBuf::from(&app.navigation_state.current_path);
        let current_folder_modified = mod_hint; // reuse already-computed value
                                                // CRITICAL FIX: Do NOT use FileEntry::from_path() here!
                                                // from_path() calls std::fs::metadata() which uses CreateFileW internally.
                                                // On OneDrive, this can block the UI thread for 30-60s on cloud-only files.
                                                // This function runs EVERY FRAME — even a 1ms delay compounds.
                                                // Build the entry with defaults instead; size/modified are not needed for
                                                // the preview panel display of the current directory.
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let mut entry = FileEntry {
            path: path.clone(),
            name,
            is_dir: true,
            size: 0,
            modified: current_folder_modified,
            created: Some(created_hint).filter(|&created| created > 0),
            folder_cover: None,
            drive_info: None,
            sync_status: SyncStatus::None,
            is_hidden: false,
            recycle_bin: None,
        };
        if path.to_string_lossy().len() <= 3 && path.to_string_lossy().contains(':') {
            // PERFORMANCE FIX: Use cached drive_info from items instead of calling
            // get_volume_info() which blocks on network drives EVERY FRAME.
            let label = app
                .drive_state
                .disks
                .iter()
                .find(|(p, _)| {
                    p.starts_with(&app.navigation_state.current_path)
                        || app.navigation_state.current_path.starts_with(p)
                })
                .map(|(_, l)| l.clone())
                .unwrap_or_else(|| app.navigation_state.current_path.clone());
            entry.name = label;

            // Try to find cached drive_info from computer view items
            let cached_info = app
                .all_items
                .iter()
                .find(|item| {
                    let item_str = item.path.to_string_lossy();
                    item_str.starts_with(&app.navigation_state.current_path)
                        || app
                            .navigation_state
                            .current_path
                            .starts_with(item_str.as_ref())
                })
                .and_then(|item| item.drive_info.clone())
                // Fallback: persistent drive_info_cache survives navigation away from computer view
                .or_else(|| {
                    app.drive_state
                        .cached_drive_info(&app.navigation_state.current_path)
                });

            if let Some(info) = cached_info {
                entry.drive_info = Some(info);
            } else {
                // Fallback NON-BLOCKING: avoid volume probes in render loop.
                // Detailed volume info is filled asynchronously by computer view pipeline.
                let drive_type =
                    windows_infra::detect_drive_type(&app.navigation_state.current_path);
                entry.drive_info = Some(crate::domain::file_entry::DriveInfo {
                    file_system: String::new(),
                    total_space: 0,
                    free_space: 0,
                    drive_type,
                    model: None,
                    serial_number: None,
                    firmware_revision: None,
                    bus_type: None,
                    health: None,
                });
            }
        } else {
            entry.name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| app.navigation_state.current_path.clone());
        }
        // M-12: Update cache before returning
        FOLDER_ENTRY_CACHE.with(|c| {
            *c.borrow_mut() = Some((
                app.navigation_state.current_path.clone(),
                mod_hint,
                created_hint,
                app.drive_state.drive_info_cache_epoch,
                entry.clone(),
            ));
        });
        Some(entry)
    }
}

/// Diagnostics: follows how long the panel shows a folder's size as still
/// calculating (`folder` is `None` when it shows no folder size).
fn observe_panel_folder_size(
    state: &mut crate::app::folder_size_state::FolderSizeState,
    folder: Option<&Path>,
    summary: Option<crate::app::folder_size_state::FolderContentSummary>,
    loading: bool,
    failed: bool,
    suspended: bool,
) {
    use crate::app::folder_size_state::PanelSizeDisplay;
    let display = if suspended {
        PanelSizeDisplay::Suspended
    } else if failed {
        PanelSizeDisplay::Unavailable
    } else if !loading && summary.is_some_and(|summary| summary.has_counts()) {
        PanelSizeDisplay::Shown
    } else {
        PanelSizeDisplay::Calculating
    };
    state
        .panel_wait_trace
        .observe(folder, display, std::time::Instant::now());
}

fn should_defer_folder_size_walk(folder_loading: bool, thumbnail_scroll_is_settling: bool) -> bool {
    folder_loading || thumbnail_scroll_is_settling
}

fn physical_panel_ui_id(parent_id: egui::Id, panel: ActivePanel) -> egui::Id {
    let panel_salt = match panel {
        ActivePanel::Left => "file_panel_left",
        ActivePanel::Right => "file_panel_right",
    };
    parent_id.with(panel_salt)
}

fn render_physical_panel_content(
    app: &mut ImageViewerApp,
    ui: &mut egui::Ui,
    panel: ActivePanel,
    content_rect: egui::Rect,
    clip_rect: egui::Rect,
) -> Option<super::folder_error::Back> {
    let panel_id = physical_panel_ui_id(ui.id(), panel);
    crate::ui::new_tab_request::set_render_panel(
        ui.ctx(),
        panel,
        !app.navigation_state.is_recycle_bin_view
            && app.renaming_state.is_none()
            && !app.file_panel_input_blocked_by_drag_move_confirmation(),
    );
    let response = ui.scope_builder(
        egui::UiBuilder::new().id(panel_id).max_rect(content_rect),
        |ui| {
            ui.set_clip_rect(content_rect.intersect(clip_rect));
            render_single_panel_content(app, ui)
        },
    );
    crate::ui::new_tab_request::set_render_panel(ui.ctx(), panel, false);
    response.inner
}

pub(super) fn render_central_panel_layout(app: &mut ImageViewerApp, root_ui: &mut egui::Ui) {
    // Docked first, below both file panels, so they fit what remains. Outside
    // the central panel, whose fill would show through a translucent dock.
    crate::ui::components::shelf_dock::render(app, root_ui);

    let dark_mode = root_ui.visuals().dark_mode;
    let background = crate::ui::theme::palette::background(
        root_ui.ctx(),
        if dark_mode {
            egui::Color32::from_rgb(45, 45, 45)
        } else {
            egui::Color32::WHITE
        },
    );
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(crate::ui::theme::effects::content(
            root_ui.ctx(),
            background,
        )))
        .show(root_ui, |ui| {
            // CLIP FIX: Ensure central panel content cannot overflow into sidebars.
            ui.set_clip_rect(ui.max_rect());

            if app.dual_panel_enabled {
                render_dual_panel(app, ui);
            } else {
                let panel = app.dual_panel_active;
                let content_rect = ui.available_rect_before_wrap().intersect(ui.clip_rect());
                if render_physical_panel_content(app, ui, panel, content_rect, ui.clip_rect())
                    .is_some()
                {
                    app.go_back();
                }
            }
        });
}

/// Render the dual-panel split view inside the central panel area.
fn render_dual_panel(app: &mut ImageViewerApp, ui: &mut egui::Ui) {
    let total_rect = ui.available_rect_before_wrap().intersect(ui.clip_rect());
    if total_rect.width() <= 1.0 || total_rect.height() <= 1.0 {
        return;
    }

    let separator_width = 3.0_f32.min(total_rect.width());
    let content_width = (total_rect.width() - separator_width).max(0.0);
    if content_width <= 1.0 {
        return;
    }
    let min_panel_width = 120.0_f32.min(content_width * 0.5);
    let min_split_ratio = min_panel_width / content_width;
    let max_split_ratio = 1.0 - min_split_ratio;
    let ratio = app
        .layout
        .dual_panel_split_ratio
        .clamp(min_split_ratio, max_split_ratio);
    let left_width = (content_width * ratio).floor();
    let right_width = content_width - left_width;

    let left_rect =
        egui::Rect::from_min_size(total_rect.min, egui::vec2(left_width, total_rect.height()));
    let right_rect = egui::Rect::from_min_size(
        egui::pos2(
            total_rect.min.x + left_width + separator_width,
            total_rect.min.y,
        ),
        egui::vec2(right_width, total_rect.height()),
    );

    // Draw vertical separator
    let sep_rect = egui::Rect::from_min_size(
        egui::pos2(left_rect.right(), total_rect.min.y),
        egui::vec2(separator_width, total_rect.height()),
    );
    ui.painter().rect_filled(
        sep_rect,
        0.0,
        crate::ui::theme::palette::border(
            ui.ctx(),
            if ui.visuals().dark_mode {
                egui::Color32::from_rgb(60, 60, 60)
            } else {
                egui::Color32::from_rgb(200, 200, 200)
            },
        ),
    );

    // ── Draggable separator ──
    let sep_hover_rect = sep_rect.expand(3.0);
    let sep_response = ui.allocate_rect(sep_hover_rect, egui::Sense::drag());
    if sep_response.hovered() || sep_response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if sep_response.dragged() {
        if let Some(pointer_pos) = ui.input(|i| i.pointer.interact_pos()) {
            let left_width = (pointer_pos.x - total_rect.left() - separator_width * 0.5)
                .clamp(min_panel_width, content_width - min_panel_width);
            app.layout.dual_panel_split_ratio =
                (left_width / content_width).clamp(min_split_ratio, max_split_ratio);
        }
    }
    if sep_response.drag_stopped() {
        app.save_preferences();
    }

    // Determine which panel is active vs inactive
    let mut active = app.dual_panel_active;

    // ── Focus indicator geometry for the active panel ──
    let focus_stroke_width = 2.0;
    let focus_stroke_margin = 1.0;
    let focus_border_reserved = focus_stroke_width + focus_stroke_margin;
    let focus_color = crate::ui::theme::current_palette(ui.ctx()).map_or(
        if ui.visuals().dark_mode {
            egui::Color32::from_rgb(80, 160, 255)
        } else {
            egui::Color32::from_rgb(0, 100, 220)
        },
        |p| p.accent,
    );

    let dark = ui.visuals().dark_mode;
    let tab_title = |path: &str| -> String {
        if path == COMPUTER_VIEW_ID {
            t!("nav.computer").to_string()
        } else if path == RECYCLE_BIN_VIEW_ID {
            t!("nav.recycle_bin").to_string()
        } else if let Some(display) = app.virtual_view_display_name_for_path(path) {
            display
        } else {
            Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string())
        }
    };
    let inactive_live_path = app
        .dual_panel_inactive_state
        .as_ref()
        .map(|snapshot| snapshot.path.as_str());

    let (left_live_path, right_live_path) = match active {
        ActivePanel::Left => (
            Some(app.navigation_state.current_path.as_str()),
            inactive_live_path,
        ),
        ActivePanel::Right => (
            inactive_live_path,
            Some(app.navigation_state.current_path.as_str()),
        ),
    };

    let tab_strip_height = super::panel_tab_bar::TAB_STRIP_HEIGHT + focus_border_reserved;
    // Keep tab controls clear of the focus outline and separator's drag margin.
    let left_tab_strip_rect = super::panel_tab_bar::panel_tab_strip_rect(
        left_rect,
        tab_strip_height,
        focus_border_reserved,
    );
    let right_tab_strip_rect = super::panel_tab_bar::panel_tab_strip_rect(
        right_rect,
        tab_strip_height,
        focus_border_reserved,
    );
    // The lower strip meets the file area; the tab bar paints its own inactive
    // surface above this so gaps between neighboring tabs stay inactive-colored.
    let tab_strip_bg = crate::ui::theme::palette::surface(
        ui.ctx(),
        if dark {
            egui::Color32::from_rgb(45, 45, 45)
        } else {
            egui::Color32::WHITE
        },
    );
    let tab_strip_bg = crate::ui::theme::effects::base(ui.ctx(), tab_strip_bg);
    ui.painter()
        .rect_filled(left_tab_strip_rect, 0.0, tab_strip_bg);
    ui.painter()
        .rect_filled(right_tab_strip_rect, 0.0, tab_strip_bg);

    let mut panel_tab_action = None;
    if let Some(panel_tabs) = app.tab_manager.active().dual_panel_tabs.as_ref() {
        let workspace_id = app.tab_manager.active().id;
        let left_titles = panel_tabs
            .left
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let path = if index == panel_tabs.left.active_tab {
                    left_live_path.unwrap_or(&tab.snapshot.path)
                } else {
                    &tab.snapshot.path
                };
                tab_title(path)
            })
            .collect::<Vec<_>>();
        let right_titles = panel_tabs
            .right
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let path = if index == panel_tabs.right.active_tab {
                    right_live_path.unwrap_or(&tab.snapshot.path)
                } else {
                    &tab.snapshot.path
                };
                tab_title(path)
            })
            .collect::<Vec<_>>();
        if let Some(action) = render_panel_tab_bar(
            ui,
            left_tab_strip_rect,
            workspace_id,
            ActivePanel::Left,
            active,
            &panel_tabs.left,
            &left_titles,
            &app.tag_definitions,
            &app.pinned_folders,
            left_live_path,
            &app.sidebar_tree,
            app.auto_expand_folder_tree,
            app.is_item_dragging,
            panel_tabs.can_add_tab(),
            app.cache_manager.computer_icon.as_ref(),
            &mut app.svg_icon_manager,
            &mut app.item_icon_loader,
        ) {
            panel_tab_action = Some(action);
        }
        if let Some(action) = render_panel_tab_bar(
            ui,
            right_tab_strip_rect,
            workspace_id,
            ActivePanel::Right,
            active,
            &panel_tabs.right,
            &right_titles,
            &app.tag_definitions,
            &app.pinned_folders,
            right_live_path,
            &app.sidebar_tree,
            app.auto_expand_folder_tree,
            app.is_item_dragging,
            panel_tabs.can_add_tab(),
            app.cache_manager.computer_icon.as_ref(),
            &mut app.svg_icon_manager,
            &mut app.item_icon_loader,
        ) {
            panel_tab_action = Some(action);
        }
    }

    // During an item drag, activate a dwell-hovered pane tab before rendering
    // either grid. A release on the same frame then targets the new folder.
    if app.is_item_dragging
        && !app.file_panel_input_blocked_by_drag_move_confirmation()
        && !app.navigation_state.show_settings_window
        && !app.context_menu.is_open
    {
        // Take only a tab switch: drops on the strip are handled below.
        if let Some(PanelTabAction::Select(panel, index)) = panel_tab_action {
            panel_tab_action = None;
            app.dual_panel_select_tab(panel, index);
            active = app.dual_panel_active;
            ui.ctx().request_repaint();
        }
    }

    // A drop on a pane's tab strip must complete before the panes render: on
    // the same release their list views would otherwise finish the drag
    // themselves (cancel it, or move into the other pane's folder).
    match panel_tab_action.take() {
        Some(PanelTabAction::DropItemsTo(folder)) => {
            app.drop_dragged_items_into(&folder);
            ui.ctx().request_repaint();
        }
        Some(PanelTabAction::OpenDraggedFolders(panel)) => {
            app.open_dragged_folders_in_new_tabs(Some(panel));
            active = app.dual_panel_active;
            ui.ctx().request_repaint();
        }
        other => panel_tab_action = other,
    }

    let active_rect = match active {
        ActivePanel::Left => left_rect,
        ActivePanel::Right => right_rect,
    };

    // ── Content areas (below tabs) ──
    let left_content_rect = egui::Rect::from_min_max(
        egui::pos2(left_rect.min.x, left_rect.min.y + tab_strip_height),
        left_rect.max,
    );
    let right_content_rect = egui::Rect::from_min_max(
        egui::pos2(right_rect.min.x, right_rect.min.y + tab_strip_height),
        right_rect.max,
    );

    let reserve_active_focus_border = |panel: ActivePanel, rect: egui::Rect| -> egui::Rect {
        if panel != active {
            return rect;
        }

        let min = egui::pos2(
            (rect.min.x + focus_border_reserved).min(rect.max.x),
            rect.min.y,
        );
        let max = egui::pos2(
            (rect.max.x - focus_border_reserved).max(min.x),
            (rect.max.y - focus_border_reserved).max(rect.min.y),
        );
        egui::Rect::from_min_max(min, max)
    };

    let left_content_rect = reserve_active_focus_border(ActivePanel::Left, left_content_rect);
    let right_content_rect = reserve_active_focus_border(ActivePanel::Right, right_content_rect);

    let (active_content_rect, inactive_content_rect) = match active {
        ActivePanel::Left => (left_content_rect, right_content_rect),
        ActivePanel::Right => (right_content_rect, left_content_rect),
    };

    // ── Cross-panel drag target: pre-set before rendering so the active
    //    panel's bridge code doesn't cancel the drag when mouse is over
    //    the inactive panel. ──
    let file_panel_input_blocked = app.file_panel_input_blocked_by_drag_move_confirmation();

    if app.is_item_dragging && !file_panel_input_blocked {
        let hover_pos = ui.input(|i| i.pointer.hover_pos());
        if let Some(pos) = hover_pos {
            let inactive_tab_strip = match active {
                ActivePanel::Left => right_tab_strip_rect,
                ActivePanel::Right => left_tab_strip_rect,
            };
            if inactive_content_rect.contains(pos) || inactive_tab_strip.contains(pos) {
                // Mouse is over the inactive panel. Store its path even for
                // virtual views so the active panel defers drop handling to the
                // inactive renderer, where hovered real folder items are known.
                app.drag_cross_panel_target = app
                    .dual_panel_inactive_state
                    .as_ref()
                    .map(|s| std::path::PathBuf::from(&s.path));
            } else {
                app.drag_cross_panel_target = None;
            }
        } else {
            app.drag_cross_panel_target = None;
        }
    } else {
        app.drag_cross_panel_target = None;
    }

    // External drags are evaluated by both panel renderers. Clear stale targets
    // before rendering, then let only the panel under the cursor update them.
    if app.external_drop_active {
        app.drag_target_folder = None;
        app.drag_hovered_folder = None;
        app.external_drop_inactive_folder = None;

        let external_pointer_pos = app
            .external_drop_pointer_pos
            .or_else(|| ui.input(|i| i.pointer.hover_pos()));
        if let Some(pos) = external_pointer_pos {
            let inactive_tab_strip = match active {
                ActivePanel::Left => right_tab_strip_rect,
                ActivePanel::Right => left_tab_strip_rect,
            };
            if inactive_content_rect.contains(pos) || inactive_tab_strip.contains(pos) {
                app.external_drop_inactive_folder = app
                    .dual_panel_inactive_state
                    .as_ref()
                    .map(|s| PathBuf::from(&s.path));
            }
        }
    }

    // Keep each physical panel's egui identity stable when switching between
    // dual and single layouts so its visual scroll state survives the transition.
    let central_clip = ui.clip_rect().intersect(total_rect);
    let mut back_from =
        render_physical_panel_content(app, ui, active, active_content_rect, central_clip)
            .map(|_| active);

    // ── Render INACTIVE panel content with unique ID scope ──
    app.with_inactive_panel(|app_with_inactive| {
        // The unfocused pane is still visible; only route its thumbnail requests
        // through its own generation, accepted alongside the active pane's generation.
        app_with_inactive.suppress_file_panel_keyboard = true;
        app_with_inactive.drag_drop_cross_panel_context = true;

        if render_physical_panel_content(
            app_with_inactive,
            ui,
            active.other(),
            inactive_content_rect,
            central_clip,
        )
        .is_some()
        {
            back_from = Some(active.other());
        }
        app_with_inactive.drag_drop_cross_panel_context = false;
        app_with_inactive.suppress_file_panel_keyboard = false;
    });

    // Draw the focus border after panel contents so thumbnails cannot paint over it.
    ui.painter().rect_stroke(
        active_rect.shrink(focus_stroke_margin),
        0.0,
        egui::Stroke::new(focus_stroke_width, focus_color),
        egui::StrokeKind::Inside,
    );

    // ── Click-to-focus: detect click AFTER rendering so item interactions
    //    are processed first. Only primary-button clicks may switch focus;
    //    right/middle clicks are reserved for context menus and other UI. ──
    // Modal guards and layer-aware hit testing keep clicks on toolbar popups
    // from also activating the pane underneath, even as the popup closes.
    if panel_tab_action.is_none()
        && !app.global_search.active
        && !app.navigation_state.show_settings_window
        && !file_panel_input_blocked
        && !app.context_menu.is_open
    {
        let inactive_tab_strip = match active {
            ActivePanel::Left => right_tab_strip_rect,
            ActivePanel::Right => left_tab_strip_rect,
        };
        if back_from == Some(active.other())
            || panel_focus::clicked_in_panel(ui, inactive_content_rect, inactive_tab_strip)
        {
            app.dual_panel_switch_active();
        }
        // History navigation syncs the active tab. Never run it inside the temporary pane swap.
        if back_from == Some(app.dual_panel_active) && app.can_go_back() {
            app.go_back();
        }
    }

    if let Some(action) = panel_tab_action {
        match action {
            PanelTabAction::Select(panel, index) => {
                app.dual_panel_select_tab(panel, index);
            }
            PanelTabAction::Add(panel) => {
                app.dual_panel_add_tab(panel);
            }
            PanelTabAction::Close(panel, index) => {
                app.dual_panel_close_tab(panel, index);
            }
            PanelTabAction::Detach(panel, index) => {
                app.detach_panel_tab(panel, index);
            }
            PanelTabAction::Context(panel, index, action) => {
                app.panel_tab_action(panel, index, action)
            }
            PanelTabAction::Move { panel, from, gap } => {
                app.dual_panel_move_tab(panel, from, gap);
            }
            // Completed before the panes render, above.
            PanelTabAction::DropItemsTo(_) | PanelTabAction::OpenDraggedFolders(_) => {}
        }
    }
}

/// Render a single panel's content (loading / empty / grid or list view).
/// Extracted so it can be used by both single and dual panel modes.
fn render_single_panel_content(
    app: &mut ImageViewerApp,
    ui: &mut egui::Ui,
) -> Option<super::folder_error::Back> {
    use crate::domain::file_entry::ViewMode;

    let file_panel_input_blocked = app.file_panel_input_blocked_by_drag_move_confirmation();
    app.refresh_column_sort(ui.ctx());
    app.refresh_column_grouping(ui.ctx());

    if loading_state::show_initial_loading(
        app.is_loading_folder,
        app.items.is_empty(),
        app.hold_visible_items_until_load_complete,
    ) {
        ui.centered_and_justified(|ui| {
            ui.label(rust_i18n::t!("panels.loading"));
        });

        // During loading, still update drag target so cursor feedback
        // isn't stale from the previous tab's hovered folder.
        if app.is_item_dragging && !file_panel_input_blocked {
            app.update_item_drag_target_from_hover(None);
            let (ctrl, shift, primary_released) = ui.input(|i| {
                (
                    i.modifiers.ctrl,
                    i.modifiers.shift,
                    i.pointer.primary_released(),
                )
            });
            // When the mouse is over the inactive panel (cross-panel drag),
            // defer to the inactive panel's handler so drag_target_folder
            // is resolved from the inactive panel's items (subfolder support).
            if primary_released
                && (app.drag_cross_panel_target.is_none() || app.drag_drop_cross_panel_context)
            {
                app.complete_item_drag(ctrl, shift);
            }
        }
    } else if app.folder_load_error.is_some() {
        return super::folder_error::render(app, ui);
    } else if app.items.is_empty() && !matches!(app.view_mode, ViewMode::Miller | ViewMode::List) {
        let response = ui
            .centered_and_justified(|ui| {
                ui.label(rust_i18n::t!("panels.empty_folder"));
            })
            .response
            .on_hover_cursor(egui::CursorIcon::Default);

        // During an active drag, update the drop target to the current folder
        // even though there are no items to hover over.
        if app.is_item_dragging && !file_panel_input_blocked {
            app.update_item_drag_target_from_hover(None);
            let (ctrl, shift, primary_released) = ui.input(|i| {
                (
                    i.modifiers.ctrl,
                    i.modifiers.shift,
                    i.pointer.primary_released(),
                )
            });
            // When the mouse is over the inactive panel (cross-panel drag),
            // defer to the inactive panel's handler so drag_target_folder
            // is resolved from the inactive panel's items (subfolder support).
            if primary_released
                && (app.drag_cross_panel_target.is_none() || app.drag_drop_cross_panel_context)
            {
                app.complete_item_drag(ctrl, shift);
            }
        }

        // Handle context menu on empty area
        let interact_response = ui
            .interact(
                response.rect,
                ui.id().with("empty_bg"),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::Default);

        if !file_panel_input_blocked && interact_response.secondary_clicked() {
            app.context_menu.target_paths.clear();

            // Use current path for shell menu
            let paths = if app.navigation_state.is_recycle_bin_view {
                vec![]
            } else {
                vec![std::path::PathBuf::from(&app.navigation_state.current_path)]
            };

            // Prepare state
            let pos = ui.input(|i| i.pointer.hover_pos().unwrap_or_default());

            // Set state first
            app.context_menu.open(pos, None, paths.clone(), true);
            app.capture_context_menu_panel_origin();

            // Then populate items
            app.populate_context_menu(ui.ctx(), &paths, true, None);
        }
    } else {
        app.cache_manager.prune_stale_folder_preview_loading();
        let t_view_render = std::time::Instant::now();
        match app.view_mode {
            ViewMode::Grid => app.render_grid_view(ui),
            ViewMode::List => app.render_list_view(ui),
            ViewMode::ColumnList => app.render_column_list_view(ui),
            ViewMode::Miller => app.render_miller_columns_view(ui),
        }
        let view_ms = t_view_render.elapsed().as_millis();
        if view_ms > 120 {
            log::warn!(
                "[PERF-CENTRAL] Slow list/grid render: {}ms view={:?} items={} all_items={} search_len={} loading={} pending_thumbs={} pending_uploads={} visible_range={:?}",
                view_ms,
                app.view_mode,
                app.items.len(),
                app.all_items.len(),
                app.search_query.len(),
                app.is_loading_folder,
                app.pending_thumbnails.len(),
                app.cache_manager.pending_upload_set.len(),
                app.visible_index_range,
            );
        }

        if app.is_loading_folder {
            let rect = ui.max_rect();
            let status_rect = egui::Rect::from_min_size(
                rect.right_bottom() - egui::vec2(124.0, 22.0),
                egui::vec2(110.0, 16.0),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(status_rect), |ui| {
                ui.label(
                    egui::RichText::new(rust_i18n::t!("panels.updating").to_string())
                        .size(11.0)
                        .color(egui::Color32::from_gray(130)),
                );
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{physical_panel_ui_id, should_defer_folder_size_walk};
    use crate::app::dual_panel::ActivePanel;
    use eframe::egui;

    #[test]
    fn physical_panel_ids_are_stable_across_layouts() {
        let central_panel_id = egui::Id::new("central_panel");
        let mono_left = physical_panel_ui_id(central_panel_id, ActivePanel::Left);
        let dual_left = physical_panel_ui_id(central_panel_id, ActivePanel::Left);
        let right = physical_panel_ui_id(central_panel_id, ActivePanel::Right);

        assert_eq!(mono_left, dual_left);
        assert_ne!(mono_left, right);
    }

    #[test]
    fn idle_panel_does_not_wait_for_thumbnail_queues() {
        // Thumbnail queues must not be a prerequisite for details requests,
        // regardless of panel layout or whether pending uploads can drain.
        assert!(!should_defer_folder_size_walk(false, false));
    }

    #[test]
    fn folder_size_still_waits_for_loading_or_active_scroll() {
        assert!(should_defer_folder_size_walk(true, false));
        assert!(should_defer_folder_size_walk(false, true));
        assert!(should_defer_folder_size_walk(true, true));
    }

    #[test]
    fn folder_size_is_released_after_loading_and_scroll_settle() {
        assert!(should_defer_folder_size_walk(true, true));
        assert!(should_defer_folder_size_walk(false, true));
        assert!(!should_defer_folder_size_walk(false, false));
    }
}
