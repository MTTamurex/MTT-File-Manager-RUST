//! User preferences save/load
//!
//! This module handles saving application state to the SQLite database.
//!
//! PERFORMANCE: the frame loop submits debounced snapshots to a dedicated
//! writer. Lock and disk waits happen only there, never on the UI thread.

use crate::app::dual_panel::ActivePanel;
use crate::app::navigation_state::QuickAccessPlacement;
use crate::app::state::ImageViewerApp;
use crate::domain::file_entry::{FoldersPosition, ViewMode};
use crate::domain::special_paths::{is_tag_view_path, is_virtual_path, COMPUTER_VIEW_ID};
use crate::infrastructure::diagnostic_logger;
use std::time::{Duration, SystemTime};

pub(crate) mod writer;

fn view_mode_preference_value(view_mode: ViewMode) -> &'static str {
    view_mode.preference_value()
}

/// Shared by the background wakeup and the preference flush/retry check.
pub(crate) const PREFERENCES_FLUSH_INTERVAL: Duration = Duration::from_secs(1);
const FINAL_PREFERENCES_FLUSH_TIMEOUT: Duration = Duration::from_millis(250);

impl ImageViewerApp {
    /// Marks preferences as dirty (deferred write).
    /// The frame loop submits the snapshot later; a worker persists it.
    pub fn save_preferences(&mut self) {
        self.preferences_dirty = true;
    }

    pub(crate) fn preferences_pending(&self) -> bool {
        self.preferences_dirty
            || self.tab_preferences.layout_dirty
            || self.command_bar_visibility_dirty
            || self.command_bar_layout_dirty
            || self.window_effects_dirty
            || self.shortcuts != self.submitted_shortcuts
            || self
                .preference_writer
                .as_ref()
                .is_some_and(writer::PreferenceWriter::has_pending)
    }

    /// Flushes dirty preferences to SQLite if enough time has passed.
    /// Called once per frame from the update loop.
    pub fn flush_preferences_if_needed(&mut self) {
        self.columns.folder_widths.poll_pending();
        if self
            .preference_writer
            .as_ref()
            .is_some_and(|writer| writer.take_failure())
        {
            log::warn!("[PREFERENCES] Background write failed; retrying pending changes");
        }
        if !self.preferences_pending()
            || self.preferences_last_save.elapsed() < PREFERENCES_FLUSH_INTERVAL
        {
            return;
        }
        if self.preferences_dirty {
            self.enqueue_preferences();
        } else if self.command_bar_visibility_dirty {
            self.save_command_bar_preference();
        } else if self.command_bar_layout_dirty {
            self.save_command_bar_layout();
        } else if self.window_effects_dirty {
            self.save_window_effects(false);
        } else if self.tab_preferences.layout_dirty {
            self.save_tab_layout(false);
        } else if self.shortcuts != self.submitted_shortcuts {
            self.save_shortcut_preferences();
        } else if self
            .preference_writer
            .as_mut()
            .is_some_and(|writer| writer.retry_failed().is_some() || writer.is_stopped())
        {
            // Also throttle retries when the replacement thread could not start.
            self.preferences_last_save = std::time::Instant::now();
        }
    }

    /// Submits final preferences and waits at most 250 ms (for exit).
    pub fn force_save_preferences(&mut self) -> bool {
        let deadline = std::time::Instant::now() + FINAL_PREFERENCES_FLUSH_TIMEOUT;
        let id = self.enqueue_preferences();
        let persisted = id.is_some_and(|id| {
            self.preference_writer.as_ref().is_some_and(|writer| {
                writer.wait(
                    id,
                    deadline.saturating_duration_since(std::time::Instant::now()),
                )
            })
        });
        let widths_persisted = self
            .columns
            .folder_widths
            .flush(deadline.saturating_duration_since(std::time::Instant::now()));
        if !persisted {
            self.preferences_dirty = true;
        }
        persisted && widths_persisted
    }

    /// Immediate submission, not immediate disk I/O. Settings changes use this;
    /// only shutdown/update paths should wait for persistence.
    pub fn save_preferences_async(&mut self) {
        self.enqueue_preferences();
    }

    pub(crate) fn save_command_bar_preference(&mut self) {
        // Other windows may have saved newer settings since this window opened.
        let update = vec![self.explorer_preferences.command_bar_preference()];
        self.command_bar_visibility_dirty = self.submit_preferences(update).is_none();
        if self.command_bar_visibility_dirty && !self.preferences_dirty {
            // Retry just this edit if the writer could not be started.
            self.preferences_last_save = std::time::Instant::now();
        }
    }

    pub(crate) fn save_command_bar_layout(&mut self) {
        let update = vec![self.explorer_preferences.command_bar_layout.preference()];
        self.command_bar_layout_dirty = self.submit_preferences(update).is_none();
        if self.command_bar_layout_dirty && !self.preferences_dirty {
            self.preferences_last_save = std::time::Instant::now();
        }
    }

    pub(crate) fn save_shortcut_preferences(&mut self) {
        if self.shortcuts == self.submitted_shortcuts {
            return;
        }
        let changes = self
            .shortcuts
            .changes_since(&self.submitted_shortcuts)
            .collect();
        if self.submit_preferences(changes).is_some() {
            // The writer retains accepted edits through coalescing and retries.
            self.submitted_shortcuts.clone_from(&self.shortcuts);
        } else if !self.preferences_dirty {
            self.preferences_last_save = std::time::Instant::now();
        }
    }

    pub(crate) fn save_folder_size_policy_preference(&mut self) {
        self.folder_size_policy_dirty = true;
        self.save_preferences_async();
    }

    /// During a slider drag use the normal debounce. On release, submit just
    /// the edited value, leaving other windows' preferences alone.
    pub(crate) fn save_window_effects(&mut self, dragging: bool) {
        let pending = dragging
            || self
                .submit_preferences(vec![self.window_effects.preference()])
                .is_none();
        if pending && !self.preferences_dirty && (!dragging || !self.window_effects_dirty) {
            self.preferences_last_save = std::time::Instant::now();
        }
        self.window_effects_dirty = pending;
    }

    /// Debounce divider movement and submit the final width on release.
    /// Layout changes need no snapshot of the current listing or session.
    pub(crate) fn save_tab_layout(&mut self, dragging: bool) {
        let pending = dragging
            || self
                .submit_preferences(self.tab_preferences.layout.preferences())
                .is_none();
        if pending && !self.preferences_dirty && (!dragging || !self.tab_preferences.layout_dirty) {
            self.preferences_last_save = std::time::Instant::now();
        }
        self.tab_preferences.layout_dirty = pending;
    }

    pub(crate) fn save_global_search_engine_preference(&mut self) {
        self.global_search_engine_dirty = true;
        self.save_preferences_async();
    }

    // Even a zero-timeout SQLite write can wait for disk I/O during commit.
    // Queue only this adaptive value without resetting the full snapshot debounce.
    pub(crate) fn enqueue_upload_budget(&mut self) {
        let update = vec![("upload_budget_ms", self.upload_budget_ms.to_string())];
        self.upload_budget_persist_pending = self.submit_preferences(update).is_none();
    }

    fn submit_preferences(&mut self, entries: Vec<(&'static str, String)>) -> Option<u64> {
        if self.preference_writer.is_none() {
            self.preference_writer = writer::PreferenceWriter::new(self.app_state_db.clone()).ok();
        }
        self.preference_writer.as_mut()?.submit(entries)
    }

    fn enqueue_preferences(&mut self) -> Option<u64> {
        self.sync_to_tab();
        self.preferences_last_save = std::time::Instant::now();
        self.preferences_dirty = true;
        let mut snapshot = self.collect_preferences();
        if self.window_effects_dirty {
            snapshot.push(self.window_effects.preference());
        }
        // A different window may have changed this preference since startup.
        // Only an explicit selection in this window should write the key.
        if self.item_border_colors_dirty {
            snapshot.push((
                crate::ui::item_border_colors::PREFERENCE_KEY,
                self.item_border_colors.serialize(),
            ));
        }
        if self.command_bar_layout_dirty {
            snapshot.push(self.explorer_preferences.command_bar_layout.preference());
        }
        if self.quick_sort_dirty {
            snapshot.extend(self.quick_sort.preferences());
        }
        if self.tab_preferences.layout_dirty {
            snapshot.extend(self.tab_preferences.layout.preferences());
        }
        if self.reuse_open_tabs_dirty {
            snapshot.push((
                "reuse_open_tabs",
                self.tab_preferences.reuse_open_tabs.to_string(),
            ));
        }
        if self.global_search_engine_dirty {
            snapshot.push((
                crate::workers::global_search_worker::ENGINE_PREFERENCE,
                self.global_search.engine.preference_value().to_owned(),
            ));
        }
        // Same rule: only a change made in this window writes the key.
        if self.folder_size_policy_dirty {
            snapshot.push((
                crate::infrastructure::folder_size_policy::PREFERENCE_KEY,
                crate::infrastructure::folder_size_policy::current().to_preference(),
            ));
        }
        let id = self.submit_preferences(snapshot)?;
        self.preferences_dirty = false;
        self.window_effects_dirty = false;
        self.item_border_colors_dirty = false;
        self.command_bar_visibility_dirty = false;
        self.command_bar_layout_dirty = false;
        self.quick_sort_dirty = false;
        self.tab_preferences.layout_dirty = false;
        self.submitted_shortcuts.clone_from(&self.shortcuts);
        self.upload_budget_persist_pending = false;
        self.reuse_open_tabs_dirty = false;
        self.global_search_engine_dirty = false;
        self.folder_size_policy_dirty = false;
        Some(id)
    }

    fn collect_preferences(&self) -> Vec<(&'static str, String)> {
        let mut prefs: Vec<(&'static str, String)> = Vec::with_capacity(50);
        prefs.push((
            "startup_location",
            self.startup_location.preference_value().to_owned(),
        ));
        prefs.push(("startup_custom_path", self.startup_custom_path.clone()));
        self.global_search.view.append_preferences(&mut prefs);
        prefs.push((
            "new_tab_location",
            self.tab_preferences.location.preference_value().to_owned(),
        ));
        prefs.push((
            "new_tab_custom_path",
            self.tab_preferences.custom_path.clone(),
        ));
        prefs.push((
            "auto_expand_folder_tree",
            self.auto_expand_folder_tree.to_string(),
        ));
        prefs.push((
            "archive_open_mode",
            self.tab_preferences
                .archive_open
                .preference_value()
                .to_owned(),
        ));
        prefs.push((
            "activate_new_tabs",
            self.tab_preferences.activate_new_tabs.to_string(),
        ));
        prefs.push((
            "date_format",
            crate::domain::date_format::date_format()
                .preference_value()
                .to_owned(),
        ));

        // Always save the "normal" (unlocked) values so that locked-folder
        // overrides don't corrupt the persisted global preferences.
        prefs.push(("sort_mode", self.sort_mode_normal.preference_value()));
        prefs.push((
            "sort_mode_computer",
            self.sort_mode_computer.preference_value(),
        ));
        prefs.push(("sort_mode_normal", self.sort_mode_normal.preference_value()));
        if let Ok(columns) = serde_json::to_string(&self.columns.preferences) {
            prefs.push(("list_columns", columns));
        }

        prefs.push((
            "sort_descending",
            (if self.sort_descending_normal {
                "true"
            } else {
                "false"
            })
            .to_string(),
        ));

        let folders_pos_str = match self.folders_position_normal {
            FoldersPosition::First => "first",
            FoldersPosition::Last => "last",
            FoldersPosition::Mixed => "mixed",
        };
        prefs.push(("folders_position", folders_pos_str.to_string()));
        prefs.push((
            "group_mode",
            self.group_mode_normal.preference_value().to_string(),
        ));
        prefs.push(("group_descending", self.group_descending_normal.to_string()));

        // UI preferences
        prefs.push(("thumbnail_size", self.thumbnail_size.to_string()));

        prefs.push((
            "view_mode",
            view_mode_preference_value(self.view_mode_normal).to_string(),
        ));

        prefs.push((
            "show_preview_panel",
            (if self.show_preview_panel {
                "true"
            } else {
                "false"
            })
            .to_string(),
        ));
        prefs.push((
            "show_recycle_bin",
            (if self.show_recycle_bin {
                "true"
            } else {
                "false"
            })
            .to_string(),
        ));
        prefs.push((
            "show_quick_access",
            (if self.show_quick_access {
                "true"
            } else {
                "false"
            })
            .to_string(),
        ));
        prefs.push((
            "minimize_to_tray",
            if self.minimize_to_tray {
                "true"
            } else {
                "false"
            }
            .to_string(),
        ));
        prefs.extend(
            self.explorer_preferences
                .preferences(self.command_bar_visibility_dirty),
        );
        prefs.push((
            "quick_access_placement",
            match self.quick_access_placement {
                QuickAccessPlacement::Sidebar => "sidebar",
                QuickAccessPlacement::Horizontal => "horizontal",
            }
            .to_string(),
        ));
        prefs.push((
            "show_tags",
            (if self.show_tags { "true" } else { "false" }).to_string(),
        ));
        prefs.push(("upload_budget_ms", self.upload_budget_ms.to_string()));
        prefs.push((
            "active_tag_filter",
            self.active_tag_filter
                .map(|id| id.to_string())
                .unwrap_or_default(),
        ));

        // Window state persistence
        prefs.push(("window_width", self.layout.saved_window_width.to_string()));
        prefs.push(("window_height", self.layout.saved_window_height.to_string()));
        prefs.extend(
            self.layout
                .settings_window_geometry
                .and_then(|geometry| geometry.preference()),
        );
        prefs.extend(
            self.layout
                .properties_window_size
                .and_then(|size| serde_json::to_string(&size).ok())
                .map(|value| (crate::app::properties::SIZE_PREFERENCE_KEY, value)),
        );
        prefs.push((
            "window_is_maximized",
            (if self.layout.saved_is_maximized {
                "true"
            } else {
                "false"
            })
            .to_string(),
        ));

        // Dual panel state persistence
        prefs.push((
            "dual_panel_enabled",
            (if self.dual_panel_enabled {
                "true"
            } else {
                "false"
            })
            .to_string(),
        ));
        prefs.push((
            "dual_panel_active",
            match self.dual_panel_active {
                ActivePanel::Left => "left",
                ActivePanel::Right => "right",
            }
            .to_string(),
        ));
        prefs.push((
            "dual_panel_split_ratio",
            self.layout.dual_panel_split_ratio.to_string(),
        ));
        prefs.push((
            "dual_panel_active_view_mode",
            view_mode_preference_value(self.view_mode).to_string(),
        ));

        // Persist inactive panel's path so it restores to its own folder.
        // Always write the key: preference batches only upsert, so omitting it
        // would leave an old inactive path in the database.
        let inactive_path = self
            .dual_panel_inactive_state
            .as_ref()
            .map(|snapshot| snapshot.path.as_str())
            .filter(|path| {
                !path.is_empty()
                    && !path.starts_with("shell:")
                    && (*path == COMPUTER_VIEW_ID
                        || is_tag_view_path(path)
                        || !is_virtual_path(path))
            })
            .unwrap_or_default();
        prefs.push(("dual_panel_inactive_path", inactive_path.to_string()));
        let inactive_view_mode = self
            .dual_panel_inactive_state
            .as_ref()
            .map(|snapshot| snapshot.view_mode)
            .unwrap_or(self.view_mode);
        prefs.push((
            "dual_panel_inactive_view_mode",
            view_mode_preference_value(inactive_view_mode).to_string(),
        ));

        match crate::tabs::TabManagerSession::from_tab_manager(&self.tab_manager).to_json() {
            Ok(session) => prefs.push(("tab_session", session)),
            Err(error) => log::warn!("[PREFERENCES] Could not serialize open tabs: {error}"),
        }

        // Sidebar widths persistence - only save valid values
        let left_to_save = self.layout.sidebar_left_width.max(150.0);
        let right_to_save = self.layout.sidebar_right_width.max(250.0);
        prefs.push(("sidebar_left_width", left_to_save.to_string()));
        prefs.push(("sidebar_right_width", right_to_save.to_string()));

        prefs.push((
            "sidebar_quick_access_height",
            self.layout
                .sidebar_quick_access_height
                .map(|height| height.to_string())
                .unwrap_or_default(),
        ));
        // Section collapse flags restart expanded. Do not persist a temporary
        // collapsed layout's limit as the next session's expanded height.
        let drives_height =
            if let Some(saved) = self.layout.sidebar_drives_height_before_collapse_all {
                saved
            } else if self.collapse_cloud_drives
                || self.collapse_local_disks
                || self.collapse_network_drives
                || self.collapse_network_locations
            {
                self.layout
                    .sidebar_drives_heights
                    .get(&[false; 4])
                    .copied()
                    .unwrap_or(self.layout.sidebar_drives_height)
            } else {
                self.layout.sidebar_drives_height
            };
        prefs.push((
            "sidebar_drives_height",
            drives_height
                .map(|height| height.to_string())
                .unwrap_or_default(),
        ));
        prefs.push((
            "sidebar_tag_order",
            crate::app::operations::tag_ops::serialize_sidebar_tag_order(&self.sidebar_tag_ids),
        ));
        let mut collapsed_ids: Vec<i64> = self.sidebar_tags_collapsed.iter().copied().collect();
        collapsed_ids.sort_unstable();
        prefs.push((
            "sidebar_tags_collapsed",
            crate::app::operations::tag_ops::serialize_sidebar_tag_order(&collapsed_ids),
        ));

        // Save last active folder from current tab
        let last_folder = self.navigation_state.current_path.clone();
        // Save if it's a real path or "This PC" (but not other virtual views or shell URIs)
        if !last_folder.is_empty()
            && !last_folder.starts_with("shell:")
            && (last_folder == COMPUTER_VIEW_ID || !is_virtual_path(&last_folder))
        {
            prefs.push(("last_folder", last_folder));
        }

        // The player persists media_volume itself. Never include the main
        // window's cached value in an asynchronous snapshot: the player could
        // open and save a newer volume before that snapshot reaches the disk.

        // Show hidden files toggle
        prefs.push((
            "show_hidden_files",
            (if self.show_hidden_files {
                "true"
            } else {
                "false"
            })
            .to_string(),
        ));

        // Language preference
        prefs.push(("language", rust_i18n::locale().to_string()));

        prefs.push((
            crate::ui::clipboard_feedback::PREFERENCE_KEY,
            self.clipboard_highlights.serialize(),
        ));
        // Theme preference
        let theme_str = self.theme_mode.preference();
        prefs.push(("theme_mode", theme_str.to_string()));
        prefs.push((
            crate::ui::list_stripes::PREFERENCE_KEY,
            self.list_stripes_enabled.to_string(),
        ));
        prefs.push((
            crate::ui::always_on_top::PREFERENCE_KEY,
            self.always_on_top.to_string(),
        ));
        prefs.push((
            crate::ui::date_age_colors::PREFERENCE_KEY,
            self.date_age_colors.enabled.to_string(),
        ));
        prefs.push((
            crate::ui::date_age_colors::COLORS_PREFERENCE_KEY,
            self.date_age_colors.serialize_colors(),
        ));
        prefs.push((
            crate::ui::drive_usage_colors::PREFERENCE_KEY,
            self.drive_usage_colors.serialize(),
        ));
        prefs.push((
            crate::ui::file_type_colors::PREFERENCE_KEY,
            self.file_type_colors.enabled.to_string(),
        ));
        prefs.push((
            crate::ui::file_type_colors::COLORS_PREFERENCE_KEY,
            self.file_type_colors.serialize_colors(),
        ));
        prefs.push((
            crate::app::subtree_search_state::PREFERENCE_KEY,
            self.local_search_include_subfolders.to_string(),
        ));
        prefs.push((
            crate::domain::folder_appearance::FolderAppearance::PREFERENCE_KEY,
            self.folder_appearance.preference(),
        ));
        prefs.push((
            crate::domain::icon_pack::IconPack::PREFERENCE_KEY,
            self.icon_pack.preference().to_string(),
        ));
        prefs.push((
            crate::domain::icon_pack::IconWeight::PREFERENCE_KEY,
            self.icon_weight.preference().to_string(),
        ));
        prefs.push((
            crate::domain::icon_area::IconAreas::PREFERENCE_KEY,
            self.icon_areas.preference(),
        ));
        prefs.push((
            crate::ui::media_previews::THUMBNAILS_KEY,
            self.show_thumbnails.to_string(),
        ));
        prefs.push((
            crate::ui::media_previews::FOLDER_PREVIEWS_KEY,
            self.show_folder_previews.to_string(),
        ));
        prefs.push((
            crate::ui::interface_scale::PREFERENCE_KEY,
            self.interface_scale.to_string(),
        ));

        // GPU backend preference
        prefs.push(("gpu_backend", self.gpu_backend_preference.clone()));
        prefs.push((
            crate::ui::components::mpv::video_gpu::PREFERENCE_KEY,
            self.video_gpu_preference.key().to_string(),
        ));

        // Cleanup feature preferences + run history (local audit trail)
        prefs.push((
            "cleanup_age_hours",
            self.cleanup_state.preferred_age_hours.to_string(),
        ));
        prefs.push((
            "cleanup_delete_mode",
            self.cleanup_state
                .delete_mode
                .preference_value()
                .to_string(),
        ));
        prefs.push((
            "cleanup_history",
            crate::domain::cleanup::CleanupRunSummary::encode_history(&self.cleanup_state.history),
        ));

        prefs.push((
            "scroll_interpolation",
            if self.scroll_interpolation_enabled {
                "true".to_string()
            } else {
                "false".to_string()
            },
        ));

        // Diagnostic mode preference
        prefs.push((
            diagnostic_logger::DIAGNOSTIC_MODE_KEY,
            if self.diagnostic_mode {
                "true".to_string()
            } else {
                "false".to_string()
            },
        ));
        prefs.push((
            diagnostic_logger::DIAGNOSTIC_MODE_ENABLED_AT_KEY,
            diagnostic_logger::format_enabled_at_preference(self.diagnostic_mode_enabled_at)
                .unwrap_or_default(),
        ));

        // Include shortcut edits only if their separate submission failed.
        prefs.extend(self.shortcuts.changes_since(&self.submitted_shortcuts));

        // Save list view column widths - Regular view
        prefs.push((
            "list_col_name_width",
            self.layout.list_col_name_width.to_string(),
        ));
        prefs.push((
            "list_col_date_width",
            self.layout.list_col_date_width.to_string(),
        ));
        prefs.push((
            "list_col_type_width",
            self.layout.list_col_type_width.to_string(),
        ));
        prefs.push((
            "list_col_size_width",
            self.layout.list_col_size_width.to_string(),
        ));
        // Save list view column widths - OneDrive view
        prefs.push((
            "list_col_onedrive_name_width",
            self.layout.list_col_onedrive_name_width.to_string(),
        ));
        prefs.push((
            "list_col_onedrive_date_width",
            self.layout.list_col_onedrive_date_width.to_string(),
        ));
        prefs.push((
            "list_col_onedrive_type_width",
            self.layout.list_col_onedrive_type_width.to_string(),
        ));
        prefs.push((
            "list_col_onedrive_size_width",
            self.layout.list_col_onedrive_size_width.to_string(),
        ));
        prefs.push((
            "list_col_onedrive_status_width",
            self.layout.list_col_onedrive_status_width.to_string(),
        ));
        // Save list view column widths - Computer view
        prefs.push((
            "list_col_computer_name_width",
            self.layout.list_col_computer_name_width.to_string(),
        ));
        prefs.push((
            "list_col_computer_total_width",
            self.layout.list_col_computer_total_width.to_string(),
        ));
        prefs.push((
            "list_col_computer_free_width",
            self.layout.list_col_computer_free_width.to_string(),
        ));

        prefs
    }

    pub fn set_diagnostic_mode(&mut self, enabled: bool) {
        self.set_diagnostic_mode_with_reason(enabled, "manual");
    }

    fn set_diagnostic_mode_with_reason(&mut self, enabled: bool, disable_reason: &'static str) {
        // The settings checkbox updates `self.diagnostic_mode` before calling
        // this method, so that field alone cannot tell whether the logger still
        // needs to transition. Compare the requested value with the logger's
        // actual state so a disable request closes the active file.
        let logger_matches_state = diagnostic_logger::is_enabled() == enabled;
        if logger_matches_state {
            return;
        }

        if enabled {
            let enabled_since = self
                .diagnostic_mode_enabled_at
                .unwrap_or_else(SystemTime::now);
            match diagnostic_logger::enable_file_logging_with_since(enabled_since) {
                Ok(_) => {
                    self.diagnostic_mode = true;
                    self.diagnostic_mode_enabled_at = Some(enabled_since);
                    log::info!("[DIAGNOSTIC] Diagnostic mode enabled");
                    diagnostic_logger::diag_info(
                        "diagnostic_mode",
                        "enabled",
                        &[diagnostic_logger::field_label("activation", "manual")],
                    );
                }
                Err(error) => {
                    self.diagnostic_mode = false;
                    self.diagnostic_mode_enabled_at = None;
                    log::error!(
                        "[DIAGNOSTIC] Failed to enable diagnostic logging: {}",
                        error
                    );
                }
            }
        } else {
            if diagnostic_logger::is_enabled() {
                diagnostic_logger::diag_info(
                    "diagnostic_mode",
                    "disabled",
                    &[diagnostic_logger::field_label("reason", disable_reason)],
                );
                log::info!("[DIAGNOSTIC] Diagnostic mode disabled");
            }
            diagnostic_logger::disable_file_logging();
            self.diagnostic_mode = false;
            self.diagnostic_mode_enabled_at = None;
        }

        self.save_preferences();
        self.save_preferences_async();
    }

    pub fn auto_disable_diagnostic_mode_if_needed(&mut self) {
        if diagnostic_logger::take_output_failure() {
            self.notifications.warning(
                "Diagnostic logging encountered an output error. Check disk space and permissions.",
            );
        }
        if !self.diagnostic_mode {
            return;
        }

        if diagnostic_logger::is_preference_expired(
            self.diagnostic_mode_enabled_at,
            SystemTime::now(),
        ) {
            log::info!("[DIAGNOSTIC] Auto-disabling diagnostic mode after 24 hours");
            self.set_diagnostic_mode_with_reason(false, "expired_24h");
        }
    }

    pub fn open_diagnostic_log_folder(&mut self) {
        match diagnostic_logger::ensure_log_directory() {
            Ok(path) => {
                // This explicit settings action must bypass the settings navigation guard.
                if self.open_locations_in_new_tabs(
                    self.dual_panel_active,
                    &[path.to_string_lossy().into_owned()],
                    false,
                ) {
                    self.navigation_state.show_settings_window = false;
                }
            }
            Err(error) => {
                diagnostic_logger::diag_warn("diagnostic_mode", "open_log_folder_failed", &[]);
                log::warn!(
                    "[DIAGNOSTIC] Failed to open diagnostic log folder: {}",
                    error
                );
                self.notifications.warning(error);
            }
        }
    }
}
