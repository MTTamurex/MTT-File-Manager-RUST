use crate::app::sidebar_mode::SidebarMode;
use crate::domain::grid_preferences::GridPreferences;
use std::collections::HashMap;

mod command_bar;
pub use command_bar::CommandBarLayout;

/// How the detailed list decides column widths.
/// `AutoFit`: sizes columns to content, spare space goes to the name column.
/// `RememberPerFolder`: manual widths edited by the user, saved per folder.
/// `FitToPanel`: scales every visible column so they all fit in the panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListColumnSizeMode {
    #[default]
    AutoFit,
    RememberPerFolder,
    FitToPanel,
}

impl ListColumnSizeMode {
    fn persisted_value(self) -> &'static str {
        match self {
            Self::AutoFit => "auto",
            Self::RememberPerFolder => "remember",
            Self::FitToPanel => "fit_panel",
        }
    }

    fn from_persisted_value(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::AutoFit),
            "remember" => Some(Self::RememberPerFolder),
            "fit_panel" => Some(Self::FitToPanel),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExplorerPreferences {
    pub grid: GridPreferences,
    pub column_size_mode: ListColumnSizeMode,
    pub type_to_search: bool,
    pub hover_preview: bool,
    pub command_bar_layout: CommandBarLayout,
    pub hide_command_bar: bool,
    pub sidebar_unified_scroll: bool,
    pub native_copy_engine: bool,
    pub auto_dismiss_successful_transfers: bool,
    pub confirm_recycle_delete: bool,
    /// MTT engine only: same-volume items are recycled by writing the
    /// Recycle Bin entry directly instead of through Shell.
    pub direct_recycle: bool,
    /// MTT engine only: each copy is compared byte for byte with its source.
    pub verify_copies: bool,
    pub auto_dismiss_successful_deletions: bool,
    /// "Copy path" wraps each path in quotes, as File Explorer does.
    pub copy_path_quotes: bool,
    /// "Copy path" writes `/` instead of `\`.
    pub copy_path_forward_slashes: bool,
    pub sidebar_mode: SidebarMode,
    /// When not pinned, the details panel opens over the content from the
    /// window edge instead of staying hidden.
    pub autohide_preview_panel: bool,
}

impl Default for ExplorerPreferences {
    fn default() -> Self {
        Self {
            grid: GridPreferences::default(),
            column_size_mode: ListColumnSizeMode::AutoFit,
            type_to_search: false,
            hover_preview: true,
            command_bar_layout: CommandBarLayout::Traditional,
            hide_command_bar: false,
            sidebar_unified_scroll: false,
            native_copy_engine: false,
            auto_dismiss_successful_transfers: false,
            confirm_recycle_delete: true,
            direct_recycle: false,
            verify_copies: false,
            auto_dismiss_successful_deletions: false,
            copy_path_quotes: true,
            copy_path_forward_slashes: false,
            sidebar_mode: SidebarMode::Normal,
            autohide_preview_panel: false,
        }
    }
}

impl ExplorerPreferences {
    pub(crate) fn configure_copy_runtime(
        &self,
        runtime: &crate::infrastructure::copy_engine::CopyRuntime,
    ) {
        use std::sync::atomic::Ordering::Relaxed;

        runtime.enabled.store(self.native_copy_engine, Relaxed);
        runtime
            .skip_recycle_confirmation
            .store(!self.confirm_recycle_delete, Relaxed);
        runtime.direct_recycle.store(self.direct_recycle, Relaxed);
        runtime.verify_copies.store(self.verify_copies, Relaxed);
    }

    pub(crate) fn load(prefs: &HashMap<String, String>) -> Self {
        Self {
            grid: GridPreferences::load(prefs),
            column_size_mode: prefs
                .get("list_column_size_mode")
                .and_then(|value| ListColumnSizeMode::from_persisted_value(value))
                .unwrap_or_else(|| {
                    // Databases saved before the three-mode picker kept a pair of
                    // booleans; "remember" was always on when automatic sizing was
                    // off, so that pair maps onto the two legacy modes.
                    let auto_resize_columns = prefs
                        .get("auto_resize_columns")
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(true);
                    if auto_resize_columns {
                        ListColumnSizeMode::AutoFit
                    } else {
                        ListColumnSizeMode::RememberPerFolder
                    }
                }),
            type_to_search: prefs.get("type_to_search").is_some_and(|v| v == "true"),
            hover_preview: prefs
                .get("hover_preview")
                .and_then(|value| value.parse().ok())
                .unwrap_or(true),
            command_bar_layout: CommandBarLayout::load(prefs),
            hide_command_bar: prefs
                .get("hide_command_bar")
                .and_then(|value| value.parse().ok())
                .unwrap_or(false),
            sidebar_unified_scroll: prefs
                .get("sidebar_unified_scroll")
                .and_then(|value| value.parse().ok())
                .unwrap_or(false),
            native_copy_engine: prefs
                .get("native_copy_engine")
                .and_then(|value| value.parse().ok())
                .unwrap_or(false),
            auto_dismiss_successful_transfers: prefs
                .get("auto_dismiss_successful_transfers")
                .and_then(|value| value.parse().ok())
                .unwrap_or(false),
            confirm_recycle_delete: prefs
                .get("confirm_recycle_delete")
                .and_then(|value| value.parse().ok())
                .unwrap_or(true),
            direct_recycle: prefs
                .get("direct_recycle")
                .and_then(|value| value.parse().ok())
                .unwrap_or(false),
            verify_copies: prefs
                .get("verify_copies")
                .and_then(|value| value.parse().ok())
                .unwrap_or(false),
            auto_dismiss_successful_deletions: prefs
                .get("auto_dismiss_successful_deletions")
                .and_then(|value| value.parse().ok())
                .unwrap_or(false),
            copy_path_quotes: prefs
                .get("copy_path_quotes")
                .and_then(|value| value.parse().ok())
                .unwrap_or(true),
            copy_path_forward_slashes: prefs
                .get("copy_path_forward_slashes")
                .and_then(|value| value.parse().ok())
                .unwrap_or(false),
            sidebar_mode: SidebarMode::load(prefs),
            autohide_preview_panel: prefs
                .get("autohide_preview_panel")
                .and_then(|value| value.parse().ok())
                .unwrap_or(false),
        }
    }

    pub(crate) fn command_bar_preference(self) -> (&'static str, String) {
        ("hide_command_bar", self.hide_command_bar.to_string())
    }

    pub(crate) fn preferences(
        self,
        command_bar_visibility_changed: bool,
    ) -> impl Iterator<Item = (&'static str, String)> {
        [
            (
                "list_column_size_mode",
                self.column_size_mode.persisted_value().to_string(),
            ),
            ("type_to_search", self.type_to_search.to_string()),
            ("hover_preview", self.hover_preview.to_string()),
            ("native_copy_engine", self.native_copy_engine.to_string()),
            (
                "auto_dismiss_successful_transfers",
                self.auto_dismiss_successful_transfers.to_string(),
            ),
            (
                "confirm_recycle_delete",
                self.confirm_recycle_delete.to_string(),
            ),
            ("direct_recycle", self.direct_recycle.to_string()),
            ("verify_copies", self.verify_copies.to_string()),
            (
                "auto_dismiss_successful_deletions",
                self.auto_dismiss_successful_deletions.to_string(),
            ),
            (
                "sidebar_unified_scroll",
                self.sidebar_unified_scroll.to_string(),
            ),
            ("copy_path_quotes", self.copy_path_quotes.to_string()),
            (
                "copy_path_forward_slashes",
                self.copy_path_forward_slashes.to_string(),
            ),
            self.sidebar_mode.preference(),
            (
                "autohide_preview_panel",
                self.autohide_preview_panel.to_string(),
            ),
        ]
        .into_iter()
        .chain(self.grid.preferences())
        // Command bar visibility and layout are saved independently on explicit edits.
        .chain(command_bar_visibility_changed.then(|| self.command_bar_preference()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_invalid_preferences_preserve_current_behavior() {
        assert!(!ExplorerPreferences::default().type_to_search);
        assert!(!ExplorerPreferences::default().native_copy_engine);
        assert!(!ExplorerPreferences::default().hide_command_bar);
        assert!(!ExplorerPreferences::default().sidebar_unified_scroll);
        assert_eq!(
            ExplorerPreferences::load(&HashMap::new()),
            ExplorerPreferences::default()
        );
        let prefs = HashMap::from([
            ("list_column_size_mode".into(), "invalid".into()),
            ("auto_resize_columns".into(), "invalid".into()),
            ("remember_column_widths".into(), "invalid".into()),
            ("type_to_search".into(), "invalid".into()),
            ("hover_preview".into(), "invalid".into()),
            ("hide_command_bar".into(), "invalid".into()),
            ("sidebar_unified_scroll".into(), "invalid".into()),
            ("native_copy_engine".into(), "invalid".into()),
            ("auto_dismiss_successful_transfers".into(), "invalid".into()),
            ("confirm_recycle_delete".into(), "invalid".into()),
            ("direct_recycle".into(), "invalid".into()),
            ("auto_dismiss_successful_deletions".into(), "invalid".into()),
        ]);
        assert_eq!(
            ExplorerPreferences::load(&prefs),
            ExplorerPreferences::default()
        );
    }

    #[test]
    fn legacy_boolean_preferences_map_to_the_matching_modes() {
        let auto = HashMap::from([
            ("auto_resize_columns".to_string(), "true".to_string()),
            ("remember_column_widths".to_string(), "false".to_string()),
        ]);
        assert_eq!(
            ExplorerPreferences::load(&auto).column_size_mode,
            ListColumnSizeMode::AutoFit
        );
        let remember = HashMap::from([
            ("auto_resize_columns".to_string(), "false".to_string()),
            ("remember_column_widths".to_string(), "true".to_string()),
        ]);
        assert_eq!(
            ExplorerPreferences::load(&remember).column_size_mode,
            ListColumnSizeMode::RememberPerFolder
        );
        // The three-mode key wins whenever it is present and valid.
        let both = HashMap::from([
            ("list_column_size_mode".to_string(), "fit_panel".to_string()),
            ("auto_resize_columns".to_string(), "false".to_string()),
        ]);
        assert_eq!(
            ExplorerPreferences::load(&both).column_size_mode,
            ListColumnSizeMode::FitToPanel
        );
    }

    #[test]
    fn options_round_trip_independently() {
        for column_size_mode in [
            ListColumnSizeMode::AutoFit,
            ListColumnSizeMode::RememberPerFolder,
            ListColumnSizeMode::FitToPanel,
        ] {
            for hover_preview in [false, true] {
                for sidebar_unified_scroll in [false, true] {
                    for auto_dismiss_successful_transfers in [false, true] {
                        let options = ExplorerPreferences {
                            grid: GridPreferences::default(),
                            column_size_mode,
                            type_to_search: !sidebar_unified_scroll,
                            hover_preview,
                            command_bar_layout: CommandBarLayout::Traditional,
                            hide_command_bar: !sidebar_unified_scroll,
                            sidebar_unified_scroll,
                            native_copy_engine: false,
                            auto_dismiss_successful_transfers,
                            confirm_recycle_delete: !auto_dismiss_successful_transfers,
                            direct_recycle: hover_preview,
                            verify_copies: !sidebar_unified_scroll,
                            auto_dismiss_successful_deletions: auto_dismiss_successful_transfers,
                            copy_path_quotes: !hover_preview,
                            copy_path_forward_slashes: sidebar_unified_scroll,
                            sidebar_mode: if hover_preview {
                                SidebarMode::AutoHide
                            } else {
                                SidebarMode::Compact
                            },
                            autohide_preview_panel: !hover_preview,
                        };
                        let prefs = options
                            .preferences(true)
                            .map(|(key, value)| (key.to_string(), value))
                            .collect();
                        assert_eq!(ExplorerPreferences::load(&prefs), options);
                    }
                }
            }
        }
    }

    #[test]
    fn startup_loads_saved_options_from_database() {
        use crate::app::init_preferences::StartupPreferences;
        use crate::infrastructure::app_state_db::AppStateDb;

        let db = AppStateDb::new_in_memory().unwrap();
        assert_eq!(
            StartupPreferences::load(&db).explorer_preferences,
            ExplorerPreferences::default()
        );
        let options = ExplorerPreferences {
            grid: GridPreferences {
                layout: crate::domain::grid_preferences::ThumbnailLayout::Gallery,
                media_badge: crate::domain::grid_preferences::MediaBadge::Extension,
                folder_style: crate::domain::folder_appearance::FolderPreviewStyle::Open,
                show_folder_sizes: true,
                show_file_sizes: true,
            },
            column_size_mode: ListColumnSizeMode::RememberPerFolder,
            type_to_search: true,
            hover_preview: false,
            command_bar_layout: CommandBarLayout::Traditional,
            hide_command_bar: true,
            sidebar_unified_scroll: true,
            native_copy_engine: true,
            auto_dismiss_successful_transfers: true,
            confirm_recycle_delete: false,
            direct_recycle: true,
            verify_copies: true,
            auto_dismiss_successful_deletions: true,
            copy_path_quotes: false,
            copy_path_forward_slashes: true,
            sidebar_mode: SidebarMode::Compact,
            autohide_preview_panel: true,
        };
        for (key, value) in options.preferences(true) {
            db.set_preference(key, &value).unwrap();
        }
        assert_eq!(StartupPreferences::load(&db).explorer_preferences, options);
    }

    #[test]
    fn copy_engine_selection_round_trips_without_changing_other_options() {
        for enabled in [false, true] {
            let options = ExplorerPreferences {
                native_copy_engine: enabled,
                ..Default::default()
            };
            let preferences = options
                .preferences(false)
                .map(|(key, value)| (key.to_string(), value))
                .collect();
            assert_eq!(ExplorerPreferences::load(&preferences), options);
        }
    }

    #[test]
    fn startup_migrates_legacy_boolean_mode_from_the_database() {
        use crate::app::init_preferences::StartupPreferences;
        use crate::infrastructure::app_state_db::AppStateDb;

        let db = AppStateDb::new_in_memory().unwrap();
        db.set_preference("auto_resize_columns", "false").unwrap();
        db.set_preference("remember_column_widths", "true").unwrap();
        assert_eq!(
            StartupPreferences::load(&db)
                .explorer_preferences
                .column_size_mode,
            ListColumnSizeMode::RememberPerFolder
        );
    }

    #[test]
    fn sidebar_scroll_toggle_preserves_saved_section_heights() {
        use crate::app::init_preferences::StartupPreferences;
        use crate::infrastructure::app_state_db::AppStateDb;

        let db = AppStateDb::new_in_memory().unwrap();
        db.set_preference("sidebar_quick_access_height", "140")
            .unwrap();
        db.set_preference("sidebar_drives_height", "280").unwrap();
        for enabled in [true, false, true, false] {
            let options = ExplorerPreferences {
                sidebar_unified_scroll: enabled,
                ..Default::default()
            };
            for (key, value) in options.preferences(false) {
                db.set_preference(key, &value).unwrap();
            }
            let loaded = StartupPreferences::load(&db);
            assert_eq!(loaded.explorer_preferences.sidebar_unified_scroll, enabled);
            assert_eq!(loaded.sidebar_quick_access_height, Some(140.0));
            assert_eq!(loaded.sidebar_drives_height, Some(280.0));
        }
    }
}
