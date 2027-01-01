use crate::app::dual_panel::ActivePanel;
use crate::app::explorer_preferences::ExplorerPreferences;
use crate::app::navigation_state::{QuickAccessPlacement, ThemeMode};
use crate::app::shortcuts::ShortcutBindings;
use crate::domain::file_entry::{FoldersPosition, GroupMode, SortMode, ViewMode};
use crate::infrastructure::app_state_db::AppStateDb;
use crate::infrastructure::diagnostic_logger;
use crate::ui::theme;
use std::time::SystemTime;

pub(super) struct StartupPreferences {
    pub(super) sort_mode: SortMode,
    pub(super) sort_mode_computer: SortMode,
    pub(super) sort_mode_normal: SortMode,
    pub(super) sort_descending: bool,
    pub(super) folders_position: FoldersPosition,
    pub(super) group_mode: GroupMode,
    pub(super) group_descending: bool,
    pub(super) thumbnail_size: f32,
    pub(super) view_mode: ViewMode,
    pub(super) show_preview_panel: bool,
    pub(super) upload_budget_ms: f32,
    pub(super) saved_window_width: f32,
    pub(super) saved_window_height: f32,
    pub(super) saved_is_maximized: bool,
    pub(super) sidebar_left_width: f32,
    pub(super) sidebar_right_width: f32,
    pub(super) session_volume: f32,
    pub(super) show_hidden_files: bool,
    pub(super) show_recycle_bin: bool,
    pub(super) show_quick_access: bool,
    pub(super) quick_access_placement: QuickAccessPlacement,
    pub(super) auto_expand_folder_tree: bool,
    pub(super) show_tags: bool,
    pub(super) language: String,
    pub(super) theme_mode: ThemeMode,
    pub(super) window_effects: crate::domain::window_effects::WindowAppearance,
    pub(super) folder_appearance: crate::domain::folder_appearance::FolderAppearance,
    pub(super) icon_pack: crate::domain::icon_pack::IconPack,
    pub(super) icon_weight: crate::domain::icon_pack::IconWeight,
    pub(super) icon_areas: crate::domain::icon_area::IconAreas,
    pub(super) show_thumbnails: bool,
    pub(super) show_folder_previews: bool,
    pub(super) list_stripes_enabled: bool,
    pub(super) date_age_colors: crate::ui::date_age_colors::DateAgePreferences,
    pub(super) drive_usage_colors: crate::ui::drive_usage_colors::DriveUsageColors,
    pub(super) file_type_colors: crate::ui::file_type_colors::FileTypeColors,
    pub(super) item_border_colors: crate::ui::item_border_colors::ItemBorderColors,
    pub(super) always_on_top: bool,
    pub(super) local_search_include_subfolders: bool,
    pub(super) clipboard_highlights: crate::ui::clipboard_feedback::HighlightPreferences,
    pub(super) interface_scale: f32,
    pub(super) gpu_backend_preference: String,
    pub(super) video_gpu_preference: crate::ui::components::mpv::video_gpu::VideoGpuPreference,
    pub(super) scroll_interpolation_enabled: bool,
    pub(super) diagnostic_mode: bool,
    pub(super) diagnostic_mode_enabled_at: Option<SystemTime>,
    pub(super) diagnostic_mode_needs_persist: bool,
    pub(super) shortcuts: ShortcutBindings,
    pub(super) dual_panel_enabled: bool,
    pub(super) dual_panel_active: ActivePanel,
    pub(super) dual_panel_split_ratio: f32,
    pub(super) dual_panel_inactive_path: Option<String>,
    pub(super) dual_panel_active_view_mode: ViewMode,
    pub(super) dual_panel_inactive_view_mode: ViewMode,
    pub(super) active_tag_filter: Option<i64>,
    pub(super) sidebar_quick_access_height: Option<f32>,
    pub(super) sidebar_drives_height: Option<f32>,
    pub(super) sidebar_tag_order: Vec<i64>,
    pub(super) sidebar_tags_collapsed: rustc_hash::FxHashSet<i64>,
    pub(super) initial_indexing_notice_generation: Option<String>,
    pub(super) saved_tab_session: Option<crate::tabs::TabManagerSession>,
    pub(super) minimize_to_tray: bool,
    pub(super) explorer_preferences: ExplorerPreferences,
    pub(super) quick_sort: crate::app::quick_sort::QuickSortPreferences,
    pub(super) column_preferences: crate::domain::list_columns::ColumnPreferences,
    pub(super) startup_location: crate::app::startup_location::StartupLocation,
    pub(super) startup_custom_path: String,
    pub(super) tab_preferences: crate::app::tab_preferences::TabPreferences,
    pub(super) date_format: crate::domain::date_format::DateFormat,
    pub(super) global_search_engine: crate::workers::global_search_worker::SearchEngine,
    pub(super) global_search_view:
        crate::app::global_search_state::view_preferences::ViewPreferences,
    pub(super) cleanup_age_hours: u64,
    pub(super) cleanup_delete_mode: crate::domain::cleanup::CleanupDeleteMode,
    pub(super) cleanup_history: Vec<crate::domain::cleanup::CleanupRunSummary>,
}

impl StartupPreferences {
    pub(super) fn load(app_state_db: &AppStateDb) -> Self {
        // PERF: Load all preferences in a single SQL query + lock acquisition
        // instead of 18 individual get_preference() calls.
        let prefs = app_state_db.get_all_preferences();

        // Read by folder-size workers on other threads, so it lives in a
        // process-wide value rather than in the app state.
        crate::infrastructure::folder_size_policy::set(
            crate::infrastructure::folder_size_policy::FolderSizeDrives::from_preference(
                prefs
                    .get(crate::infrastructure::folder_size_policy::PREFERENCE_KEY)
                    .map(String::as_str)
                    .unwrap_or_default(),
            ),
        );

        let sort_mode = prefs
            .get("sort_mode")
            .map(|s| SortMode::from_preference(s))
            .unwrap_or(SortMode::Name);

        let sort_mode_computer = prefs
            .get("sort_mode_computer")
            .map(|s| SortMode::from_preference(s))
            .unwrap_or(SortMode::Name);

        let sort_mode_normal = prefs
            .get("sort_mode_normal")
            .map(|s| SortMode::from_preference(s))
            .unwrap_or(SortMode::Name);

        let sort_descending = prefs
            .get("sort_descending")
            .map(|s| s == "true")
            .unwrap_or(false);

        let folders_position = prefs
            .get("folders_position")
            .map(|s| match s.as_str() {
                "last" => FoldersPosition::Last,
                "mixed" => FoldersPosition::Mixed,
                _ => FoldersPosition::First,
            })
            .unwrap_or(FoldersPosition::First);

        let group_mode = prefs
            .get("group_mode")
            .map(|value| GroupMode::from_preference(value))
            .unwrap_or_default();
        let group_descending = prefs
            .get("group_descending")
            .map(|value| value == "true")
            .unwrap_or(false);

        let thumbnail_size = prefs
            .get("thumbnail_size")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(theme::THUMBNAIL_DEFAULT)
            .clamp(theme::THUMBNAIL_MIN, theme::THUMBNAIL_MAX);

        let parse_view_mode = |value: Option<&String>| {
            value
                .map(|s| ViewMode::from_preference(s))
                .unwrap_or(ViewMode::Grid)
        };

        let view_mode = parse_view_mode(prefs.get("view_mode"));

        let show_preview_panel = prefs
            .get("show_preview_panel")
            .map(|s| s != "false")
            .unwrap_or(true);

        let upload_budget_ms = prefs
            .get("upload_budget_ms")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(6.0)
            .clamp(2.0, 10.0);

        let saved_window_width = prefs
            .get("window_width")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(1280.0);
        let saved_window_height = prefs
            .get("window_height")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(720.0);
        let saved_is_maximized = prefs
            .get("window_is_maximized")
            .map(|s| s == "true")
            .unwrap_or(true);

        let sidebar_left_raw = prefs.get("sidebar_left_width");
        let sidebar_right_raw = prefs.get("sidebar_right_width");

        log::debug!(
            "[INIT] Raw sidebar values from DB: L={:?}, R={:?}",
            sidebar_left_raw,
            sidebar_right_raw
        );

        let sidebar_left_width = sidebar_left_raw
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(200.0);
        let sidebar_right_width = sidebar_right_raw
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(300.0);

        log::debug!(
            "[INIT] Parsed sidebar widths: L={}, R={}",
            sidebar_left_width,
            sidebar_right_width
        );

        let session_volume = prefs
            .get("media_volume")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);

        let show_hidden_files = prefs
            .get("show_hidden_files")
            .map(|s| s == "true")
            .unwrap_or(false);

        let show_recycle_bin = prefs
            .get("show_recycle_bin")
            .map(|s| s != "false")
            .unwrap_or(true);

        let show_quick_access = prefs
            .get("show_quick_access")
            .map(|s| s != "false")
            .unwrap_or(true);

        let quick_access_placement = prefs
            .get("quick_access_placement")
            .map(|s| match s.as_str() {
                "horizontal" => QuickAccessPlacement::Horizontal,
                _ => QuickAccessPlacement::Sidebar,
            })
            .unwrap_or_default();

        let show_tags = prefs.get("show_tags").map(|s| s != "false").unwrap_or(true);
        let auto_expand_folder_tree = prefs
            .get("auto_expand_folder_tree")
            .is_some_and(|value| value == "true");

        let language = if let Some(saved) = prefs.get("language").cloned() {
            saved
        } else if let Some(installer_lang) =
            crate::infrastructure::windows::read_installer_language()
        {
            if let Err(error) = app_state_db.set_preference("language", &installer_lang) {
                log::warn!("[PREFERENCES] Failed to persist installer language: {error}");
            }
            installer_lang
        } else {
            "pt-BR".to_string()
        };

        let theme_mode = prefs
            .get("theme_mode")
            .map(|s| ThemeMode::from_preference(s))
            .unwrap_or(ThemeMode::Light);

        let interface_scale = crate::ui::interface_scale::from_preference(
            prefs
                .get(crate::ui::interface_scale::PREFERENCE_KEY)
                .map(String::as_str),
        );

        let folder_appearance = prefs
            .get(crate::domain::folder_appearance::FolderAppearance::PREFERENCE_KEY)
            .map(|value| crate::domain::folder_appearance::FolderAppearance::from_preference(value))
            .unwrap_or_default();
        let icon_pack = prefs
            .get(crate::domain::icon_pack::IconPack::PREFERENCE_KEY)
            .map(|value| crate::domain::icon_pack::IconPack::from_preference(value))
            .unwrap_or_default();
        let icon_weight = prefs
            .get(crate::domain::icon_pack::IconWeight::PREFERENCE_KEY)
            .map(|value| crate::domain::icon_pack::IconWeight::from_preference(value))
            .unwrap_or_default();
        let icon_areas = prefs
            .get(crate::domain::icon_area::IconAreas::PREFERENCE_KEY)
            .map(|value| crate::domain::icon_area::IconAreas::from_preference(value))
            .unwrap_or_default();

        let gpu_backend_preference = prefs
            .get("gpu_backend")
            .map(|backend| match backend.as_str() {
                "dx12" => {
                    if let Err(error) = app_state_db.set_preference("gpu_backend", "auto") {
                        log::warn!("[PREFERENCES] Failed to migrate GPU backend: {error}");
                    }
                    "auto".to_string()
                }
                "gl" => {
                    if let Err(error) = app_state_db.set_preference("gpu_backend", "glow") {
                        log::warn!("[PREFERENCES] Failed to migrate GPU backend: {error}");
                    }
                    "glow".to_string()
                }
                _ => backend.clone(),
            })
            .unwrap_or_else(|| "auto".to_string());

        let video_gpu_preference = crate::ui::components::mpv::video_gpu::VideoGpuPreference::parse(
            prefs
                .get(crate::ui::components::mpv::video_gpu::PREFERENCE_KEY)
                .map(String::as_str),
        );

        let scroll_interpolation_enabled = prefs
            .get("scroll_interpolation")
            .map(|s| s != "false")
            .unwrap_or(true);

        let diagnostic_mode_requested = prefs
            .get(diagnostic_logger::DIAGNOSTIC_MODE_KEY)
            .map(|s| s == "true")
            .unwrap_or(false);
        let diagnostic_enabled_at_raw = prefs
            .get(diagnostic_logger::DIAGNOSTIC_MODE_ENABLED_AT_KEY)
            .map(String::as_str);
        let parsed_diagnostic_enabled_at =
            diagnostic_logger::parse_enabled_at_preference(diagnostic_enabled_at_raw);
        let now = SystemTime::now();
        let diagnostic_mode_enabled_at = if diagnostic_mode_requested {
            parsed_diagnostic_enabled_at.or(Some(now))
        } else {
            None
        };
        let diagnostic_mode_expired = diagnostic_mode_requested
            && diagnostic_logger::is_preference_expired(diagnostic_mode_enabled_at, now);
        let diagnostic_mode = diagnostic_mode_requested && !diagnostic_mode_expired;
        let diagnostic_mode_enabled_at = if diagnostic_mode {
            diagnostic_mode_enabled_at
        } else {
            None
        };
        let diagnostic_mode_needs_persist = (diagnostic_mode_requested
            && (parsed_diagnostic_enabled_at.is_none() || diagnostic_mode_expired))
            || (!diagnostic_mode_requested && diagnostic_enabled_at_raw.is_some());

        let shortcuts = ShortcutBindings::from_preferences(&prefs);

        let dual_panel_enabled = prefs
            .get("dual_panel_enabled")
            .map(|s| s == "true")
            .unwrap_or(false);

        let dual_panel_active = prefs
            .get("dual_panel_active")
            .map(|s| match s.as_str() {
                "right" => ActivePanel::Right,
                _ => ActivePanel::Left,
            })
            .unwrap_or(ActivePanel::Left);

        let dual_panel_split_ratio = prefs
            .get("dual_panel_split_ratio")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(0.5)
            .clamp(0.2, 0.8);

        let dual_panel_inactive_path = prefs
            .get("dual_panel_inactive_path")
            .filter(|path| !path.is_empty())
            .cloned();

        let dual_panel_active_view_mode = parse_view_mode(
            prefs
                .get("dual_panel_active_view_mode")
                .or_else(|| prefs.get("view_mode")),
        );
        let dual_panel_inactive_view_mode = parse_view_mode(
            prefs
                .get("dual_panel_inactive_view_mode")
                .or_else(|| prefs.get("view_mode")),
        );

        let active_tag_filter = prefs
            .get("active_tag_filter")
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|id| *id > 0);

        let sidebar_quick_access_height = prefs
            .get("sidebar_quick_access_height")
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|height| height.is_finite() && *height > 0.0);
        let sidebar_drives_height = prefs
            .get("sidebar_drives_height")
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|height| height.is_finite() && *height > 0.0);
        let sidebar_tag_order = prefs
            .get("sidebar_tag_order")
            .map(|value| crate::app::operations::tag_ops::parse_sidebar_tag_order(value))
            .unwrap_or_default();
        let sidebar_tags_collapsed: rustc_hash::FxHashSet<i64> = prefs
            .get("sidebar_tags_collapsed")
            .map(|value| {
                crate::app::operations::tag_ops::parse_sidebar_tag_order(value)
                    .into_iter()
                    .collect()
            })
            .unwrap_or_default();
        let initial_indexing_notice_generation =
            crate::infrastructure::windows::read_installer_installation_generation().filter(
                |generation| prefs.get("initial_indexing_completed_generation") != Some(generation),
            );
        let saved_tab_session = prefs
            .get("tab_session")
            .and_then(|value| crate::tabs::TabManagerSession::from_json(value));
        let minimize_to_tray = prefs
            .get("minimize_to_tray")
            .map(|value| value == "true")
            .unwrap_or(false);

        let cleanup_age_hours = crate::app::cleanup_state::age_hours_from_preference(
            prefs.get("cleanup_age_hours").map(String::as_str),
        );
        let cleanup_delete_mode = prefs
            .get("cleanup_delete_mode")
            .and_then(|value| {
                crate::domain::cleanup::CleanupDeleteMode::from_preference_value(value)
            })
            .unwrap_or(crate::domain::cleanup::CleanupDeleteMode::Permanent);
        let cleanup_history = prefs
            .get("cleanup_history")
            .map(|value| crate::domain::cleanup::CleanupRunSummary::decode_history(value))
            .unwrap_or_default();

        Self {
            startup_location: crate::app::startup_location::StartupLocation::from_preference(
                prefs
                    .get("startup_location")
                    .map(String::as_str)
                    .unwrap_or_default(),
            ),
            startup_custom_path: prefs
                .get("startup_custom_path")
                .cloned()
                .unwrap_or_default(),
            tab_preferences: crate::app::tab_preferences::TabPreferences::load(&prefs),
            global_search_engine:
                crate::workers::global_search_worker::SearchEngine::from_preference(
                    prefs
                        .get(crate::workers::global_search_worker::ENGINE_PREFERENCE)
                        .map(String::as_str),
                ),
            global_search_view:
                crate::app::global_search_state::view_preferences::ViewPreferences::load(&prefs),
            date_format: crate::domain::date_format::DateFormat::from_preference(
                prefs
                    .get("date_format")
                    .map(String::as_str)
                    .unwrap_or_default(),
            ),
            sort_mode,
            sort_mode_computer,
            sort_mode_normal,
            sort_descending,
            folders_position,
            group_mode,
            group_descending,
            thumbnail_size,
            view_mode,
            show_preview_panel,
            upload_budget_ms,
            saved_window_width,
            saved_window_height,
            saved_is_maximized,
            sidebar_left_width,
            sidebar_right_width,
            session_volume,
            show_hidden_files,
            show_recycle_bin,
            show_quick_access,
            quick_access_placement,
            auto_expand_folder_tree,
            show_tags,
            language,
            theme_mode,
            window_effects: crate::domain::window_effects::WindowAppearance::from_preference(
                prefs
                    .get(crate::domain::window_effects::WindowAppearance::KEY)
                    .map(String::as_str),
            ),
            folder_appearance,
            icon_pack,
            icon_weight,
            icon_areas,
            show_thumbnails: crate::ui::media_previews::from_preference(
                prefs
                    .get(crate::ui::media_previews::THUMBNAILS_KEY)
                    .map(String::as_str),
            ),
            show_folder_previews: crate::ui::media_previews::from_preference(
                prefs
                    .get(crate::ui::media_previews::FOLDER_PREVIEWS_KEY)
                    .map(String::as_str),
            ),
            clipboard_highlights: crate::ui::clipboard_feedback::HighlightPreferences::load(
                prefs
                    .get(crate::ui::clipboard_feedback::PREFERENCE_KEY)
                    .map(String::as_str),
            ),
            list_stripes_enabled: crate::ui::list_stripes::from_preference(
                prefs
                    .get(crate::ui::list_stripes::PREFERENCE_KEY)
                    .map(String::as_str),
            ),
            always_on_top: crate::ui::always_on_top::from_preference(
                prefs
                    .get(crate::ui::always_on_top::PREFERENCE_KEY)
                    .map(String::as_str),
            ),
            drive_usage_colors: crate::ui::drive_usage_colors::DriveUsageColors::load(
                prefs
                    .get(crate::ui::drive_usage_colors::PREFERENCE_KEY)
                    .map(String::as_str),
            ),
            item_border_colors: crate::ui::item_border_colors::ItemBorderColors::load(
                prefs
                    .get(crate::ui::item_border_colors::PREFERENCE_KEY)
                    .map(String::as_str),
            ),
            date_age_colors: crate::ui::date_age_colors::DateAgePreferences::load(
                prefs
                    .get(crate::ui::date_age_colors::PREFERENCE_KEY)
                    .map(String::as_str),
                prefs
                    .get(crate::ui::date_age_colors::COLORS_PREFERENCE_KEY)
                    .map(String::as_str),
            ),
            file_type_colors: crate::ui::file_type_colors::FileTypeColors::load(
                prefs
                    .get(crate::ui::file_type_colors::PREFERENCE_KEY)
                    .map(String::as_str),
                prefs
                    .get(crate::ui::file_type_colors::COLORS_PREFERENCE_KEY)
                    .map(String::as_str),
            ),
            local_search_include_subfolders: crate::app::subtree_search_state::from_preference(
                prefs
                    .get(crate::app::subtree_search_state::PREFERENCE_KEY)
                    .map(String::as_str),
            ),
            interface_scale,
            gpu_backend_preference,
            video_gpu_preference,
            scroll_interpolation_enabled,
            diagnostic_mode,
            diagnostic_mode_enabled_at,
            diagnostic_mode_needs_persist,
            shortcuts,
            dual_panel_enabled,
            dual_panel_active,
            dual_panel_split_ratio,
            dual_panel_inactive_path,
            dual_panel_active_view_mode,
            dual_panel_inactive_view_mode,
            active_tag_filter,
            sidebar_quick_access_height,
            sidebar_drives_height,
            sidebar_tag_order,
            sidebar_tags_collapsed,
            initial_indexing_notice_generation,
            saved_tab_session,
            minimize_to_tray,
            column_preferences: crate::domain::list_columns::ColumnPreferences::load(
                prefs.get("list_columns").map(String::as_str),
            ),
            explorer_preferences: ExplorerPreferences::load_at_startup(&prefs, app_state_db),
            quick_sort: crate::app::quick_sort::QuickSortPreferences::load(&prefs),
            cleanup_age_hours,
            cleanup_delete_mode,
            cleanup_history,
        }
    }
}

#[cfg(test)]
mod folder_appearance_tests;

#[cfg(test)]
mod window_effects_tests;

#[cfg(test)]
mod icon_pack_tests;

#[cfg(test)]
mod list_stripes_tests;

#[cfg(test)]
mod media_previews_tests;

#[cfg(test)]
mod drive_usage_colors_tests;

#[cfg(test)]
mod item_border_colors_tests;

#[cfg(test)]
mod clipboard_highlights_tests;

#[cfg(test)]
mod tests {
    use super::StartupPreferences;
    use crate::app::navigation_state::QuickAccessPlacement;
    use crate::domain::file_entry::GroupMode;
    use crate::infrastructure::app_state_db::AppStateDb;

    fn test_db() -> AppStateDb {
        let db = AppStateDb::new_in_memory().unwrap();
        db.set_preference("language", "en").unwrap();
        db
    }

    #[test]
    fn interface_scale_loads_saved_values_and_recovers_from_invalid_preferences() {
        let db = test_db();
        assert_eq!(StartupPreferences::load(&db).interface_scale, 1.0);
        for (value, expected) in [
            ("1.5", 1.5),
            ("2", 2.0),
            ("0.5", 1.0),
            ("3", 2.0),
            ("NaN", 1.0),
            ("inf", 1.0),
            ("invalid", 1.0),
        ] {
            db.set_preference(crate::ui::interface_scale::PREFERENCE_KEY, value)
                .unwrap();
            assert_eq!(StartupPreferences::load(&db).interface_scale, expected);
        }
    }

    #[test]
    fn quick_access_is_visible_when_preference_is_missing() {
        let db = test_db();

        assert!(StartupPreferences::load(&db).show_quick_access);
    }

    #[test]
    fn quick_access_is_hidden_when_preference_is_false() {
        let db = test_db();
        db.set_preference("show_quick_access", "false").unwrap();

        assert!(!StartupPreferences::load(&db).show_quick_access);
    }

    #[test]
    fn quick_access_placement_defaults_to_sidebar_and_loads_horizontal() {
        let db = test_db();
        assert_eq!(
            StartupPreferences::load(&db).quick_access_placement,
            QuickAccessPlacement::Sidebar
        );

        db.set_preference("quick_access_placement", "horizontal")
            .unwrap();
        assert_eq!(
            StartupPreferences::load(&db).quick_access_placement,
            QuickAccessPlacement::Horizontal
        );
    }

    #[test]
    fn scroll_interpolation_defaults_to_enabled() {
        let db = test_db();

        assert!(StartupPreferences::load(&db).scroll_interpolation_enabled);
    }

    #[test]
    fn scroll_interpolation_loads_disabled_value() {
        let db = test_db();
        db.set_preference("scroll_interpolation", "false").unwrap();

        assert!(!StartupPreferences::load(&db).scroll_interpolation_enabled);
    }

    #[test]
    fn minimize_to_tray_defaults_off_and_loads_saved_value() {
        let db = test_db();
        assert!(!StartupPreferences::load(&db).minimize_to_tray);

        db.set_preference("minimize_to_tray", "true").unwrap();
        assert!(StartupPreferences::load(&db).minimize_to_tray);
    }

    #[test]
    fn sidebar_drives_height_loads_valid_values_and_defaults_to_auto() {
        let db = test_db();
        assert!(StartupPreferences::load(&db)
            .sidebar_drives_height
            .is_none());
        db.set_preference("sidebar_drives_height", "180.5").unwrap();
        assert_eq!(
            StartupPreferences::load(&db).sidebar_drives_height,
            Some(180.5)
        );
        for value in ["", "invalid", "NaN", "inf", "-10", "0"] {
            db.set_preference("sidebar_drives_height", value).unwrap();
            assert!(StartupPreferences::load(&db)
                .sidebar_drives_height
                .is_none());
        }
    }

    #[test]
    fn quick_access_height_defaults_to_auto() {
        let db = test_db();

        assert!(StartupPreferences::load(&db)
            .sidebar_quick_access_height
            .is_none());
    }

    #[test]
    fn quick_access_height_loads_valid_value() {
        let db = test_db();
        db.set_preference("sidebar_quick_access_height", "240.5")
            .unwrap();

        assert_eq!(
            StartupPreferences::load(&db).sidebar_quick_access_height,
            Some(240.5)
        );
    }

    #[test]
    fn quick_access_height_ignores_invalid_values() {
        for value in ["", "invalid", "NaN", "-10", "0"] {
            let db = test_db();
            db.set_preference("sidebar_quick_access_height", value)
                .unwrap();

            assert!(StartupPreferences::load(&db)
                .sidebar_quick_access_height
                .is_none());
        }
    }

    #[test]
    fn grouping_defaults_to_disabled_and_round_trips() {
        let db = test_db();
        let defaults = StartupPreferences::load(&db);
        assert_eq!(defaults.group_mode, GroupMode::None);
        assert!(!defaults.group_descending);

        db.set_preference("group_mode", "date").unwrap();
        db.set_preference("group_descending", "true").unwrap();
        let loaded = StartupPreferences::load(&db);
        assert_eq!(loaded.group_mode, GroupMode::Date);
        assert!(loaded.group_descending);
    }
}
