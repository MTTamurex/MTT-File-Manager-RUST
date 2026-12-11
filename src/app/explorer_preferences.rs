use std::collections::HashMap;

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
    pub column_size_mode: ListColumnSizeMode,
    pub hover_preview: bool,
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
    /// When not pinned, the left sidebar opens over the content from the
    /// window edge instead of staying hidden.
    pub autohide_left_sidebar: bool,
    /// Same as `autohide_left_sidebar`, for the details panel.
    pub autohide_preview_panel: bool,
}

impl Default for ExplorerPreferences {
    fn default() -> Self {
        Self {
            column_size_mode: ListColumnSizeMode::AutoFit,
            hover_preview: true,
            sidebar_unified_scroll: false,
            native_copy_engine: false,
            auto_dismiss_successful_transfers: false,
            confirm_recycle_delete: true,
            direct_recycle: false,
            verify_copies: false,
            auto_dismiss_successful_deletions: false,
            copy_path_quotes: true,
            copy_path_forward_slashes: false,
            autohide_left_sidebar: false,
            autohide_preview_panel: false,
        }
    }
}

impl ExplorerPreferences {
    pub(crate) fn load(prefs: &HashMap<String, String>) -> Self {
        Self {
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
            hover_preview: prefs
                .get("hover_preview")
                .and_then(|value| value.parse().ok())
                .unwrap_or(true),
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
            autohide_left_sidebar: prefs
                .get("autohide_left_sidebar")
                .and_then(|value| value.parse().ok())
                .unwrap_or(false),
            autohide_preview_panel: prefs
                .get("autohide_preview_panel")
                .and_then(|value| value.parse().ok())
                .unwrap_or(false),
        }
    }

    pub(crate) fn preferences(self) -> [(&'static str, String); 13] {
        [
            (
                "list_column_size_mode",
                self.column_size_mode.persisted_value().to_string(),
            ),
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
            (
                "autohide_left_sidebar",
                self.autohide_left_sidebar.to_string(),
            ),
            (
                "autohide_preview_panel",
                self.autohide_preview_panel.to_string(),
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_invalid_preferences_preserve_current_behavior() {
        assert!(!ExplorerPreferences::default().native_copy_engine);
        assert!(!ExplorerPreferences::default().sidebar_unified_scroll);
        assert_eq!(
            ExplorerPreferences::load(&HashMap::new()),
            ExplorerPreferences::default()
        );
        let prefs = HashMap::from([
            ("list_column_size_mode".into(), "invalid".into()),
            ("auto_resize_columns".into(), "invalid".into()),
            ("remember_column_widths".into(), "invalid".into()),
            ("hover_preview".into(), "invalid".into()),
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
                            column_size_mode,
                            hover_preview,
                            sidebar_unified_scroll,
                            native_copy_engine: false,
                            auto_dismiss_successful_transfers,
                            confirm_recycle_delete: !auto_dismiss_successful_transfers,
                            direct_recycle: hover_preview,
                            verify_copies: !sidebar_unified_scroll,
                            auto_dismiss_successful_deletions: auto_dismiss_successful_transfers,
                            copy_path_quotes: !hover_preview,
                            copy_path_forward_slashes: sidebar_unified_scroll,
                            autohide_left_sidebar: hover_preview,
                            autohide_preview_panel: !hover_preview,
                        };
                        let prefs = options
                            .preferences()
                            .into_iter()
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
            column_size_mode: ListColumnSizeMode::RememberPerFolder,
            hover_preview: false,
            sidebar_unified_scroll: true,
            native_copy_engine: true,
            auto_dismiss_successful_transfers: true,
            confirm_recycle_delete: false,
            direct_recycle: true,
            verify_copies: true,
            auto_dismiss_successful_deletions: true,
            copy_path_quotes: false,
            copy_path_forward_slashes: true,
            autohide_left_sidebar: true,
            autohide_preview_panel: true,
        };
        for (key, value) in options.preferences() {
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
                .preferences()
                .into_iter()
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
            for (key, value) in options.preferences() {
                db.set_preference(key, &value).unwrap();
            }
            let loaded = StartupPreferences::load(&db);
            assert_eq!(loaded.explorer_preferences.sidebar_unified_scroll, enabled);
            assert_eq!(loaded.sidebar_quick_access_height, Some(140.0));
            assert_eq!(loaded.sidebar_drives_height, Some(280.0));
        }
    }
}
