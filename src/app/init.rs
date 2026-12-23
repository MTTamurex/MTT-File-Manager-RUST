//! Application initialization logic.
//!
//! This module handles the creation of the `ImageViewerApp` instance, setting up
//! asynchronous workers, channels, and loading initial state/configuration.

// use eframe::egui;
use lru::LruCache;
use std::num::NonZeroUsize;
// PERFORMANCE: FxHashSet uses faster hashing for PathBuf keys
use crate::app::startup_folder::{is_valid_startup_folder_path, validate_requested_folder};
use crate::domain::special_paths::{is_virtual_path, tag_view_path, COMPUTER_VIEW_ID};
use crate::ui::cache::FxHashSet;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use crate::application::ClipboardManager;
use crate::infrastructure::app_state_db::AppStateDb;
use crate::infrastructure::diagnostic_logger::{diag_info, diag_warn, field_label};
// use crate::ui::cache::CacheManager;
use crate::ui::context_menu::ContextMenuState;
use crate::ui::icon_loader::IconLoader;
use crate::ui::svg_icons::SvgIconManager;
use crate::ui::theme;

use super::global_search_state::GlobalSearchState;
use super::init_bootstrap::{bootstrap_app, AppBootstrap};
use super::init_preferences::StartupPreferences;
use super::init_state_builders::{
    build_drive_state, build_file_operation_state, build_folder_size_state, build_layout_state,
};
use super::init_workers::font_definitions_with_embedded_icons;
use super::navigation_state::NavigationState;
use super::state::{ImageViewerApp, LastInput};

/// Determines the initial path based on the last saved folder
/// Returns (path, is_computer_view) - if the folder is unavailable, returns "This PC"
fn determine_initial_path(app_state_db: &AppStateDb) -> (String, bool) {
    // Try to load last folder from database
    if let Some(last_folder) = app_state_db.get_preference("last_folder") {
        if !last_folder.is_empty() {
            // Restore "This PC" directly — no filesystem check needed.
            if last_folder == COMPUTER_VIEW_ID {
                log::info!("[INIT] Restoring last folder: This PC");
                diag_info(
                    "startup",
                    "restore_last_folder",
                    &[field_label("result", "computer_view")],
                );
                return (COMPUTER_VIEW_ID.to_string(), true);
            }

            // CRITICAL FIX: Use fast_path_exists() + fast_is_dir() instead of
            // path.exists() + std::fs::read_dir(). The original calls use CreateFileW
            // and FindFirstFileW which can block for 30-60s on OneDrive cloud-only
            // folders, freezing the app at startup.
            // GetFileAttributesW reads cached attributes - no network I/O.
            if is_valid_startup_folder_path(&last_folder) {
                log::info!("[INIT] Restoring last folder from preferences");
                diag_info(
                    "startup",
                    "restore_last_folder",
                    &[field_label("result", "existing_directory")],
                );
                return (last_folder, false);
            } else {
                log::warn!(
                    "[INIT] Last folder from preferences no longer exists or is not accessible; using Este Computador"
                );
                diag_warn(
                    "startup",
                    "restore_last_folder",
                    &[field_label("result", "missing_or_inaccessible")],
                );
            }
        }
    }

    // Default to "This PC" if no valid last folder
    log::info!("[INIT] No valid last folder found, starting at Este Computador");
    diag_info(
        "startup",
        "restore_last_folder",
        &[field_label("result", "default_computer_view")],
    );
    (COMPUTER_VIEW_ID.to_string(), true)
}

// Helper function also present in main.rs - could be moved to infrastructure if needed
// Function removed: using crate::infrastructure::windows::get_all_drives instead

impl ImageViewerApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::new_with_startup_folder(cc, None)
    }

    pub fn new_with_startup_folder(
        cc: &eframe::CreationContext<'_>,
        startup_folder: Option<PathBuf>,
    ) -> Self {
        crate::viewer_runtime::backend::register_context(cc);
        let ctx = cc.egui_ctx.clone();

        let AppBootstrap {
            file_entry_sender,
            file_entry_receiver,
            folder_load_failure_sender,
            folder_load_failure_receiver,
            items_rebuild_sender,
            items_rebuild_receiver,
            folder_load_pool,
            inactive_items_rebuild_sender,
            inactive_items_rebuild_receiver,
            disk_cache,
            app_state_db,
            directory_index,
            directory_cache,
            startup_preferences,
            cover_req_tx,
            cover_res_rx,
            #[cfg(feature = "notify-watcher")]
            fs_tx,
            #[cfg(feature = "notify-watcher")]
            fs_rx,
            device_event_receiver,
            thumbnail_queue,
            thumbnail_pipeline_shutdown,
            shared_gen,
            thumbnail_generation_gate,
            img_rx,
            pending_deletions,
            bulk_thumbnail_progress,
            bulk_thumbnail_scanning,
            bulk_thumbnail_total,
            bulk_thumbnail_completed,
            bulk_thumbnail_session,
            font_rx,
            icon_req_tx,
            icon_res_rx,
            metadata_loading,
            meta_res_rx,
            live_size_req_tx,
            live_size_res_rx,
            file_hash_req_tx,
            file_hash_res_rx,
            folder_preview_tx,
            folder_preview_res_rx,
            folder_preview_trace,
            folder_size_req_tx,
            folder_size_res_rx,
            folder_size_cancel,
            folder_size_latest_request_id,
            batch_size_tx,
            batch_size_rx,
            batch_size_generation,
            prefetch_tx,
            idle_warmup_tx,
            file_op_tx,
            copy_runtime,
            file_op_res_rx,
            extraction_progress,
            extraction_cancel,
            compression_sender,
            conversion_sender,
            compression_progress,
            compression_cancel,
            global_search_tx,
            global_search_res_rx,
            disk_cache_invalidation_tx,
            consistency_probe_tx,
            consistency_probe_rx,
            disks,
            cloud_roots,
            cloud_root_rx,
            drive_scan_tx,
            drive_scan_rx,
            drive_info_tx,
            drive_info_rx,
            custom_folder_icon,
        } = bootstrap_app(&ctx);
        Self::trace_startup_memory("bootstrap-ready");

        let mut startup_folder_path = startup_folder.and_then(|folder| {
            validate_requested_folder(folder)
                .map_err(|()| {
                    log::warn!("[INIT] Ignoring an invalid folder requested by the Windows shell");
                })
                .ok()
        });
        let mut startup_preferences = startup_preferences;
        let mut initial_fonts = font_definitions_with_embedded_icons();
        crate::ui::fonts::install_startup_chinese_font(
            &mut initial_fonts,
            &startup_preferences.language,
        );
        ctx.set_fonts(initial_fonts);
        let mut fixed_startup_path =
            startup_preferences.prepare_fixed_startup(startup_folder_path.as_deref());
        if let Some(session) = crate::app::tab_transfer::startup_session()
            .or_else(crate::app::instance_sessions::startup_session)
        {
            startup_preferences.saved_tab_session = Some(session);
            fixed_startup_path = None;
            startup_folder_path = None;
        }
        if fixed_startup_path.is_some() {
            startup_folder_path = None;
        }

        let StartupPreferences {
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
            window_effects,
            folder_appearance,
            icon_pack,
            icon_weight,
            icon_areas,
            show_thumbnails,
            show_folder_previews,
            list_stripes_enabled,
            date_age_colors,
            drive_usage_colors,
            file_type_colors,
            always_on_top,
            local_search_include_subfolders,
            clipboard_highlights,
            interface_scale,
            gpu_backend_preference,
            video_gpu_preference,
            scroll_interpolation_enabled,
            diagnostic_mode,
            diagnostic_mode_enabled_at,
            diagnostic_mode_needs_persist,
            shortcuts,
            dual_panel_enabled: saved_dual_panel_enabled,
            dual_panel_active: saved_dual_panel_active,
            dual_panel_split_ratio,
            dual_panel_inactive_path: saved_dual_panel_inactive_path,
            dual_panel_active_view_mode: saved_dual_panel_active_view_mode,
            dual_panel_inactive_view_mode: saved_dual_panel_inactive_view_mode,
            active_tag_filter: saved_active_tag_filter,
            sidebar_quick_access_height,
            sidebar_drives_height,
            sidebar_tag_order,
            sidebar_tags_collapsed,
            initial_indexing_notice_generation,
            mut saved_tab_session,
            minimize_to_tray,
            explorer_preferences,
            column_preferences,
            startup_location,
            startup_custom_path,
            date_format,
            tab_preferences,
            global_search_engine,
            global_search_view,
            cleanup_age_hours,
            cleanup_delete_mode,
            cleanup_history,
        } = startup_preferences;

        copy_runtime.enabled.store(
            explorer_preferences.native_copy_engine,
            std::sync::atomic::Ordering::Relaxed,
        );
        copy_runtime.skip_recycle_confirmation.store(
            !explorer_preferences.confirm_recycle_delete,
            std::sync::atomic::Ordering::Relaxed,
        );
        copy_runtime.direct_recycle.store(
            explorer_preferences.direct_recycle,
            std::sync::atomic::Ordering::Relaxed,
        );
        copy_runtime.verify_copies.store(
            explorer_preferences.verify_copies,
            std::sync::atomic::Ordering::Relaxed,
        );

        crate::domain::date_format::set_date_format(date_format);

        // Apply saved language preference
        rust_i18n::set_locale(&language);

        // Apply saved theme preference
        crate::ui::theme::apply_theme_visuals(&ctx, theme_mode);
        crate::ui::interface_scale::apply(&ctx, interface_scale);

        // Load folder locks from database
        let folder_locks = app_state_db.get_all_folder_locks();

        // Load Quick Access pinned folders from database
        let pinned_folders = app_state_db.get_all_pinned_folders();
        let folder_groups = app_state_db.get_all_folder_groups();

        // Load file tag metadata and path assignments once at startup.
        let tag_definitions: rustc_hash::FxHashMap<_, _> = app_state_db
            .get_all_tags()
            .into_iter()
            .map(|tag| (tag.id, tag))
            .collect();
        // One-time upgrade: complete legacy assignments with their ancestors
        // (implicit-parent invariant). Additive; runs before the in-memory
        // assignment map is loaded so the UI sees the repaired state.
        crate::app::operations::tag_ops::migration::run_ancestor_backfill_once(
            &app_state_db,
            &tag_definitions,
        );
        let sorted_tag_ids =
            crate::app::operations::tag_ops::build_sorted_tag_ids(&tag_definitions);
        let sidebar_tag_ids = crate::app::operations::tag_ops::reconcile_sidebar_tag_order(
            &sidebar_tag_order,
            &sorted_tag_ids,
        );
        let auto_tag_rules = app_state_db.get_auto_tag_rules();
        let mut tag_assignments = app_state_db.get_all_tag_assignments();
        let tag_assignments_normalized = Arc::new(
            crate::app::operations::tag_ops::normalized::build_tag_assignments_normalized(
                &mut tag_assignments,
                &auto_tag_rules,
                &tag_definitions,
            ),
        );
        let tag_assignments = Arc::new(tag_assignments);
        let tag_counts = app_state_db.get_tag_counts();
        let tag_path_index =
            crate::app::operations::tag_ops::path_index::TagPathIndex::build(&tag_assignments);
        let tag_persistence = crate::app::operations::tag_ops::persistence::TagPersistence::new(
            app_state_db.clone(),
            ctx.clone(),
        );
        let subtree_tag_counts =
            crate::domain::tag_tree::compute_subtree_counts(&tag_definitions, &tag_assignments);
        let organizer_rules = app_state_db.get_organizer_rules();
        let organizer_state = crate::app::organizer_state::OrganizerState::new(
            file_op_tx.clone(),
            app_state_db.clone(),
            organizer_rules,
            ctx.clone(),
        );
        let auto_tag_manager = crate::infrastructure::auto_tag::AutoTagManager::start(
            app_state_db.clone(),
            auto_tag_rules.clone(),
            tag_definitions.values().cloned().collect(),
            ctx.clone(),
        );
        if let Some(session) = saved_tab_session.as_mut() {
            session.replace_invalid_paths(|path| {
                if let Some(tag_id) = crate::domain::special_paths::tag_id_from_view_path(path) {
                    tag_definitions.contains_key(&tag_id)
                } else {
                    crate::app::startup_folder::is_valid_saved_tab_path(path)
                }
            });
            session.replace_invalid_tag_filters(|id| tag_definitions.contains_key(&id));
        }

        let (fallback_path, fallback_is_computer_view) = if let Some(path) = fixed_startup_path {
            let is_computer = path == COMPUTER_VIEW_ID;
            (path, is_computer)
        } else {
            determine_initial_path(&app_state_db)
        };
        let mut active_tag_filter =
            saved_active_tag_filter.filter(|id| tag_definitions.contains_key(id));
        let (initial_path, is_computer_view_initial) = if let Some(session) = &saved_tab_session {
            let path = session.active_path().to_owned();
            active_tag_filter = crate::domain::special_paths::tag_id_from_view_path(&path)
                .or(session.active_tab_record().active_tag_filter)
                .filter(|id| tag_definitions.contains_key(id));
            let is_computer = path == COMPUTER_VIEW_ID;
            (path, is_computer)
        } else if let Some(tag_id) = active_tag_filter {
            (tag_view_path(tag_id), false)
        } else {
            (fallback_path, fallback_is_computer_view)
        };

        // Start the dedicated shell menu worker (STA COM thread for async extraction).
        let crate::infrastructure::shell_menu_worker::ShellMenuWorkerChannels {
            request_tx: shell_menu_req_tx,
            control_tx: shell_menu_control_tx,
            response_rx: shell_menu_res_rx,
            latest_request_id: latest_shell_menu_request_id,
            pending_invocation_id: pending_shell_menu_invocation_id,
            busy: shell_menu_worker_busy,
        } = crate::infrastructure::shell_menu_worker::start_shell_menu_worker(ctx.clone());
        let pending_open_with_invocation_id =
            std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (open_with_req_tx, open_with_control_tx, open_with_res_rx) =
            crate::infrastructure::open_with_worker::start_open_with_worker(
                ctx.clone(),
                std::sync::Arc::clone(&latest_shell_menu_request_id),
                std::sync::Arc::clone(&pending_open_with_invocation_id),
            );

        let (cloud_sync_status_refresh_sender, cloud_sync_status_refresh_receiver) =
            std::sync::mpsc::channel();
        let (cloud_open_failure_sender, cloud_open_failure_receiver) = std::sync::mpsc::channel();
        let (tag_assignment_gc_sender, tag_assignment_gc_receiver) = std::sync::mpsc::channel();
        let (video_player_close_sender, video_player_close_receiver) = std::sync::mpsc::channel();

        #[cfg(feature = "notify-watcher")]
        let (notify_watcher_setup_sender, notify_watcher_setup_receiver) =
            std::sync::mpsc::channel();

        // Create all outer tabs from the saved session, falling back to the
        // legacy one-folder startup state when no valid session was persisted.
        let mut tab_manager = if let Some(session) = &saved_tab_session {
            session.clone().into_tab_manager()
        } else if is_computer_view_initial {
            crate::tabs::TabManager::new()
        } else {
            crate::tabs::TabManager::new_at_path(&initial_path)
        };
        if saved_tab_session.is_none() {
            let active = tab_manager.active_mut();
            active.view_mode = view_mode;
            active.show_preview_panel = show_preview_panel;
            active.active_tag_filter = active_tag_filter;
            active.sort_mode = sort_mode;
            active.sort_descending = sort_descending;
            active.folders_position = folders_position;
            active.group_mode = group_mode;
            active.group_descending = group_descending;
            active.dual_panel_enabled = saved_dual_panel_enabled;
            active.dual_panel_active = saved_dual_panel_active;
            active.dual_panel_split_ratio = dual_panel_split_ratio;
            if saved_dual_panel_enabled {
                active.view_mode = saved_dual_panel_active_view_mode;
            }
        }
        tab_manager.restore_tag_titles(&tag_definitions);
        let initial_tab = tab_manager.active();
        let initial_sort_mode = initial_tab.sort_mode;
        let initial_sort_descending = initial_tab.sort_descending;
        let initial_folders_position = initial_tab.folders_position;
        let initial_group_mode = initial_tab.group_mode;
        let initial_group_descending = initial_tab.group_descending;
        let initial_view_mode = initial_tab.view_mode;
        let initial_show_preview_panel = initial_tab.show_preview_panel;
        let initial_dual_panel_active = initial_tab.dual_panel_active;
        let initial_active_tag_filter = initial_tab.active_tag_filter;
        let mut initial_navigation_state =
            NavigationState::new(initial_path.clone(), is_computer_view_initial);
        initial_navigation_state.is_recycle_bin_view =
            initial_path == crate::domain::special_paths::RECYCLE_BIN_VIEW_ID;

        let initial_restore_time = Instant::now();
        let mut app = Self {
            navigation_state: initial_navigation_state,
            current_folder_modified_hint: None,
            current_folder_created_hint: None,
            folder_modified_hints: lru::LruCache::new(std::num::NonZeroUsize::new(500).unwrap()),
            folder_created_hints: lru::LruCache::new(std::num::NonZeroUsize::new(500).unwrap()),
            folder_timestamps: Default::default(),
            loaded_path: String::new(), // Start empty - will be set when first folder loads
            thumbnail_queue,
            thumbnail_pipeline_shutdown,
            image_receiver: img_rx,
            pending_thumbnails: std::collections::VecDeque::new(),
            thumbnail_request_epochs: std::collections::HashMap::new(),
            stale_items_snapshot: None,
            items: Arc::new(Vec::new()),
            folder_load_pool,
            // Async loading
            file_entry_receiver,
            file_entry_sender,
            folder_load_failure_receiver,
            folder_load_failure_sender,
            folder_load_error: None,
            folder_access: Default::default(),
            network_location_wizard: Default::default(),
            network_drive_dialog: Default::default(),
            is_loading_folder: false,
            loading_started_at: Instant::now(),
            recycle_bin_refresh_pending_at: None,
            recycle_bin_fingerprint: None,
            recycle_bin_fingerprint_check: None,
            items_rebuild_sender,
            items_rebuild_receiver,
            items_rebuild_request_id: 0,
            items_rebuild_in_flight: false,
            inactive_items_rebuild_sender,
            inactive_items_rebuild_receiver,
            deferred_inactive_items_rebuild_results: std::collections::VecDeque::new(),
            inactive_items_rebuild_registry: Arc::new(Default::default()),
            // Cover Worker
            cover_worker_sender: cover_req_tx,
            preference_writer: None,
            cover_worker_receiver: cover_res_rx,
            scanned_folders: LruCache::new(
                NonZeroUsize::new(200).expect("scanned_folders cache size must be non-zero"),
            ),
            // audio_device, // Removed
            // Folder Preview Worker (Native Windows Shell)
            folder_preview_sender: folder_preview_tx,
            folder_preview_receiver: folder_preview_res_rx,
            suppress_next_folder_preview_invalidation: FxHashSet::default(),
            // Cache Manager (unifica texture_cache, icon_cache, loading_set, etc.)
            cache_manager: crate::ui::cache::CacheManager::new_with_folder_preview_trace(
                folder_preview_trace,
            ),
            // Sorting - loaded from SQLite or defaults
            sort_mode: initial_sort_mode,
            sort_mode_computer,
            sort_mode_normal,
            sort_descending: initial_sort_descending,
            sort_descending_normal: sort_descending,
            folders_position: initial_folders_position,
            folders_position_normal: folders_position,
            group_mode: initial_group_mode,
            group_descending: initial_group_descending,
            group_projection: Arc::new(Default::default()),
            collapsed_groups_by_context: Default::default(),
            show_hidden_files,
            view_mode_normal: view_mode,
            group_mode_normal: group_mode,
            group_descending_normal: group_descending,
            disk_cache: disk_cache.clone(),
            app_state_db: app_state_db.clone(),
            organizer_state,
            directory_cache: directory_cache.clone(),
            directory_dirty_registry: Arc::new(
                crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry::new(),
            ),
            directory_index: directory_index.clone(),
            // View mode: loaded from SQLite
            view_mode: initial_view_mode,
            // Selection & Preview
            selected_file: None,
            selected_thumbnail: None,
            selected_gif: None,
            defer_preview_work_after_selection: false,
            media_preview: None,
            media_preview_owner_tab_id: None,
            video_player_process: None,
            video_player_close_sender,
            video_player_close_receiver,
            video_player_close_in_progress: false,
            pending_video_player_action: None,
            selected_metadata: None,
            show_preview_panel: initial_show_preview_panel,
            sidebar_reveal: Default::default(),
            show_recycle_bin,  // Loaded from SQLite
            show_quick_access, // Loaded from SQLite
            minimize_to_tray,
            explorer_preferences,
            default_file_manager_settings:
                crate::app::default_file_manager_state::DefaultFileManagerSettingsState::new(),
            #[cfg(feature = "online-updates")]
            updates: crate::app::update_state::UpdateState::default(),
            startup_location,
            startup_custom_path,
            tab_preferences,
            quick_access_placement, // Loaded from SQLite
            show_tags,              // Loaded from SQLite
            collapse_quick_access: false,
            collapse_cloud_drives: false,
            collapse_local_disks: false,
            collapse_network_drives: false,
            collapse_network_locations: false,
            drive_state: build_drive_state(
                disks,
                cloud_roots.clone(),
                cloud_root_rx,
                drive_scan_tx,
                drive_scan_rx,
                drive_info_tx,
                drive_info_rx,
            ),
            thumbnail_size, // Loaded from SQLite
            selected_item: None,
            multi_selection: FxHashSet::default(),
            rectangle_selection_state: None,
            is_item_dragging: false,
            item_drag_origin: crate::app::drag_drop_state::ItemDragOrigin::FileView,
            outbound_drag_input_guard:
                crate::app::drag_drop_state::OutboundDragInputGuard::Inactive,
            stale_item_drag_monitor: Default::default(),
            drag_payload_paths: Vec::new(),
            drag_payload_is_single_directory: false,
            drag_source_folder: None,
            drag_target_folder: None,
            drag_hovered_folder: None,
            drag_source_cross_panel_context: false,
            drag_cross_panel_target: None,
            drag_drop_cross_panel_context: false,
            pending_drag_move_confirmation: None,
            drag_icon_cache: None,
            external_drop_active: false,
            external_drop_pointer_pos: None,
            external_drop_inactive_folder: None,
            total_items: 0,
            // Search & Navigation (NEW)
            all_items: Arc::new(Vec::new()),
            items_revision: 0,
            search_query: String::new(),
            local_search_include_subfolders,
            subtree_search: Default::default(),
            last_grid_cols: 1,
            generation: 0,
            current_generation: shared_gen,
            thumbnail_generation_gate,
            folder_load_generation: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            ui_ctx: ctx.clone(),
            last_items_rebuild: Instant::now(),
            pending_items_rebuild: false,
            pending_items_count: 0,
            pending_post_load_visual_work: false,
            inactive_final_items_rebuild_pending: false,
            pending_all_items_clear: false,
            hold_visible_items_until_load_complete: false,
            renaming_state: None,
            focus_rename: false,
            batch_rename_state: None,
            shelf: Default::default(),
            properties_windows: Default::default(),
            folder_export: None,
            sidebar_renaming: None,
            sidebar_rename_focus: false,
            sidebar_folder_rename: None,

            #[cfg(feature = "notify-watcher")]
            watcher: None,
            #[cfg(feature = "notify-watcher")]
            notify_watcher_setup_sender,
            #[cfg(feature = "notify-watcher")]
            notify_watcher_setup_receiver,
            #[cfg(feature = "notify-watcher")]
            notify_watcher_setup_request_id: 0,
            #[cfg(feature = "notify-watcher")]
            notify_watcher_setup_pending: false,
            #[cfg(feature = "notify-watcher")]
            notify_watcher_setup_retry_after: None,
            #[cfg(feature = "notify-watcher")]
            fs_event_receiver: fs_rx,
            #[cfg(feature = "notify-watcher")]
            fs_event_sender: fs_tx,
            #[cfg(feature = "notify-watcher")]
            watcher_overflow_reload_for: None,
            #[cfg(feature = "notify-watcher")]
            watcher_overflow_reload_inactive_for: None,
            #[cfg(feature = "notify-watcher")]
            deferred_fs_events: std::collections::VecDeque::new(),
            device_event_receiver,
            last_auto_reload: Instant::now(),
            pending_auto_reload: false,
            pending_list_column_autofit: true,
            skip_next_auto_reload: false,
            pending_unlock_prompt: None,
            watcher_cooldown_until: None,
            onedrive_pin_reload_pending: Arc::new(AtomicBool::new(false)),
            watcher_fallback_polling: false,
            watcher_fallback_fs: None,
            watcher_fallback_last_probe: Instant::now(),
            watcher_fallback_signature: None,
            dual_panel_inactive_last_probe: Instant::now(),
            rdcw_unreliable_drives: std::collections::HashMap::new(),
            pending_folder_mtime_recheck: Vec::new(),
            pending_folder_cover_refresh: Vec::new(),
            pending_folder_cover_removals: std::collections::BTreeMap::new(),
            last_folder_mtime_sort: Instant::now(),
            watcher_fs_probe_cache: std::collections::HashMap::new(),
            consistency_probe_tx,
            consistency_probe_rx,
            current_folder_liveness_probe_pending: None,
            current_folder_liveness_reload_if_alive: false,

            // CLIPBOARD
            clipboard: ClipboardManager::new(),

            // CONTEXT MENU STATE
            context_menu: ContextMenuState::new(),
            shell_menu_req_tx,
            shell_menu_control_tx,
            shell_menu_res_rx,
            latest_shell_menu_request_id,
            pending_shell_menu_invocation_id,
            shell_menu_worker_busy,
            shell_menu_loading: false,
            shell_menu_request_id: 0,
            open_with_req_tx,
            open_with_control_tx,
            open_with_res_rx,
            open_with_loading: false,
            pending_open_with_invocation_id,
            context_menu_workers_active: false,

            // SESSION ICON LOADER
            item_icon_loader: {
                let mut loader = IconLoader::new();
                // Pre-set custom composed folder icon (back+front+paper_sheet).
                {
                    let (ref pixels, width, height) = custom_folder_icon;
                    loader.set_folder_icon(&ctx, pixels, width, height);
                }
                // Pre-extract special folder icons (Documents, Pictures, etc.)
                // in a single background thread so they're ready on first render.
                loader.preload_special_folder_icons();
                loader.set_cloud_root_icon_resources(&cloud_roots);
                loader
            },

            // ASYNC ICON WORKER
            icon_req_sender: icon_req_tx,
            icon_res_receiver: icon_res_rx,
            next_icon_request_id: 0,
            loading_icons: crate::ui::icon_loader::IconLoadTracker::default(),
            loading_extensions: rustc_hash::FxHashMap::default(),
            failed_extensions: LruCache::new(
                NonZeroUsize::new(1024).expect("failed extension cache size must be non-zero"),
            ),
            failed_icons: crate::ui::icon_loader::IconFailureTracker::new(
                NonZeroUsize::new(1000).expect("failed_icons cache size must be non-zero"),
            ),

            // NOTIFICATION SYSTEM
            notifications: crate::application::NotificationManager::new(),
            undo_history: Default::default(),
            pending_shell_open_confirmation: None,

            // OPTIMIZED GIF MANAGER
            gif_manager: crate::ui::components::gif_manager::GifManager::new(ctx.clone()),

            // NAVIGATION / ADDRESS BAR
            is_address_editing: false,
            show_address_history_menu: false,
            address_suggestions: Default::default(),

            // SCROLL TO SELECTED (for keyboard navigation)
            scroll_to_selected: false,
            selection_anchor: None,
            pending_select_path: None,
            pending_recycle_bin_selection: None,

            // Throttle for keyboard navigation (prevents scroll desync when holding arrow keys)
            last_keyboard_nav: Instant::now(),

            // Debounce for paste key (keys_down can fire multiple times)
            paste_key_debounce: false,

            // Debounce for Shift+Delete key
            delete_key_debounce: false,

            // Address-bar Enter must not bubble into list/grid "open selected".
            suppress_next_enter_open: false,

            // Ctrl+L: focus the address bar on the next toolbar render.
            address_bar_focus_request: false,

            // Native HWND (captured on first update)
            native_hwnd: None,

            // Shell op proxy HWND (created alongside native_hwnd)
            shell_op_proxy_hwnd: None,
            tray_exit_requested: false,

            // 3-stage startup counter
            startup_tick: 0,
            startup_cloak: None,

            // STARTUP OPTIMIZATION: Async Font Loader
            font_loader_rx: Some(font_rx),

            // Window/layout persistence
            layout: build_layout_state(
                &app_state_db,
                saved_window_width,
                saved_window_height,
                saved_is_maximized,
                sidebar_left_width,
                sidebar_right_width,
                dual_panel_split_ratio,
                sidebar_quick_access_height,
                sidebar_drives_height,
            ),

            // Metadata worker
            metadata_loading,
            metadata_res_receiver: meta_res_rx,
            metadata_cache: LruCache::new(
                NonZeroUsize::new(theme::METADATA_CACHE_SIZE.max(1))
                    .expect("METADATA_CACHE_SIZE.max(1) must be non-zero"),
            ),
            cloud_sync_status_refresh_sender,
            cloud_sync_status_refresh_receiver,
            cloud_open_failure_sender,
            cloud_open_failure_receiver,
            live_file_size_req_sender: live_size_req_tx,
            live_file_size_res_receiver: live_size_res_rx,
            live_file_size_cache: LruCache::new(
                NonZeroUsize::new(2048).expect("live file size cache size must be non-zero"),
            ),
            live_file_size_loading: Default::default(),
            file_hash_req_sender: file_hash_req_tx,
            file_hash_res_receiver: file_hash_res_rx,
            selected_file_hash: None,
            last_file_hash_selection: None,
            file_hash_loading: FxHashSet::default(),
            last_metadata_refresh: Instant::now(),
            last_metadata_path: None,

            // SVG ICON MANAGER - using embedded resources
            svg_icon_manager: SvgIconManager::new(),

            // LAST INPUT STATE
            last_input: LastInput::Mouse,

            // TAB SYSTEM
            tab_manager,

            // DUAL PANEL (split view) — disabled by default
            dual_panel_enabled: false,
            dual_panel_active: initial_dual_panel_active,
            dual_panel_inactive_state: None,
            in_inactive_panel_context: false,
            suppress_file_panel_keyboard: false,

            // FOLDER SIZE CALCULATOR
            folder_size_state: build_folder_size_state(
                copy_runtime.delete_activity.clone(),
                folder_size_req_tx,
                folder_size_res_rx,
                folder_size_cancel,
                folder_size_latest_request_id,
                batch_size_tx,
                batch_size_rx,
                batch_size_generation,
            ),

            // RECYCLE BIN CACHE
            deletion_date_cache: LruCache::new(
                NonZeroUsize::new(200).expect("deletion_date cache size must be non-zero"),
            ),

            // PERFORMANCE: Reusable buffers for grid rendering
            pending_ops: crate::ui::views::grid_view::PendingOperations::new(),
            scroll_predictor: crate::ui::views::grid_view::ScrollPredictor::new(),

            // Scroll offset for manual grid virtualization
            scroll_offset_y: 0.0,
            scroll_offset_x: 0.0,

            // PERFORMANCE: Visible item range for GPU upload prioritization
            visible_index_range: None,

            // PERFORMANCE: Cached visible paths set to avoid per-frame allocation during scroll
            visible_paths_cache: FxHashSet::default(),
            visible_group_paths: Vec::new(),
            visible_range_cached: None,

            // PERFORMANCE: Scroll state tracking for adaptive GPU upload throttling
            last_scroll_time: Instant::now(),
            last_scroll_offset: 0.0,
            frame_time_avg_ms: 0.0,
            frame_time_peak_ms: 0.0,
            last_actual_frame_ms: 0.0,
            last_update_enter: None,
            frames_tracked: 0,
            frame_hitches: 0,
            frame_hitch_ms_max: 0.0,
            last_frame_hitch_log: None,
            last_ui_enter: None,
            last_ui_exit: None,
            last_ui_active: false,
            ui_gap_hitches: 0,
            ui_gap_ms_max: 0.0,
            last_ui_gap_log: None,
            fps_avg: 0.0,
            upload_budget_ms,
            last_upload_budget_update: Instant::now(),
            upload_budget_persist_pending: false,
            last_memory_maintenance: Instant::now(),
            last_memory_trace_log: Instant::now(),
            last_texture_cache_retune: Instant::now(),
            last_user_activity: Instant::now(),
            startup_memory_trim: initial_restore_time.into(),
            idle_trim_evaluated_for: None,
            idle_trim_retry: None,
            unfocused_trim_requested_for: None,

            // INACTIVITY RECOVERY
            last_restore_time: initial_restore_time,
            minimized_duration_secs: 0.0,
            restore_burst_until: None,

            // PREFERENCES DEBOUNCE
            preferences_dirty: false,
            command_bar_visibility_dirty: false,
            window_effects_dirty: false,
            global_search_engine_dirty: false,
            folder_size_policy_dirty: false,
            folder_size_unavailable_drives: 0,
            preferences_last_save: Instant::now(),

            session_volume,

            theme_mode,
            window_effects,
            folder_appearance,
            icon_pack,
            icon_weight,
            icon_areas,
            show_thumbnails,
            show_folder_previews,
            list_stripes_enabled,
            date_age_colors,
            drive_usage_colors,
            file_type_colors,
            always_on_top,
            clipboard_highlights,
            interface_scale,
            system_theme_dark: theme_mode.resolve_dark(),
            last_system_theme_poll: Instant::now(),

            active_gpu_backend: String::new(), // Set after construction from render_state
            gpu_backend_preference,
            video_gpu_preference,
            active_gpu_device: String::new(),
            gpu_cross_adapter_display: None,
            gpu_single_adapter: false,
            scroll_interpolation_enabled,
            diagnostic_mode,
            diagnostic_mode_enabled_at,
            submitted_shortcuts: shortcuts.clone(),
            shortcuts,
            shortcut_editor: crate::app::shortcuts::ShortcutEditorState::default(),
            command_palette: crate::app::command_palette::CommandPaletteState::default(),

            folder_locks,
            current_folder_locked: false,
            pending_pinned_navigation: None,

            pinned_folders,
            folder_groups,
            auto_expand_folder_tree,
            auto_reveal_last_path: String::new(),
            auto_reveal_last_owner: None,
            save_group_name: String::new(),
            show_save_group_dialog: false,

            tag_definitions,
            sorted_tag_ids,
            sidebar_tag_ids,
            tag_assignments,
            tag_assignments_normalized,
            tag_path_index,
            tag_persistence,
            tag_updates: Default::default(),
            tag_assignments_epoch: 0,
            tag_counts,
            subtree_tag_counts,
            tag_assignment_gc_sender,
            tag_assignment_gc_receiver,
            pending_tag_view_hides: rustc_hash::FxHashMap::default(),
            purge_worker_state: Some(
                crate::app::operations::tag_ops::purge_worker::PurgeWorkerState::new(),
            ),
            active_tag_filter: initial_active_tag_filter,
            collapse_tags: false,
            sidebar_tags_collapsed,
            show_tag_manager: false,
            tag_manager_new_name: String::new(),
            tag_manager_new_color: crate::domain::file_tag::TagColor::Red,
            tag_manager_new_parent: None,
            tag_manager_edit_names: rustc_hash::FxHashMap::default(),
            tag_manager_delete_confirm: None,
            pending_tag_cascade: None,
            auto_tag_rules,
            auto_tag_manager,
            auto_tag_status: rustc_hash::FxHashMap::default(),
            auto_tag_new_folder: None,
            auto_tag_new_tag: None,
            auto_tag_new_include_subfolders: true,
            auto_tag_delete_confirm: None,

            // SIDEBAR FOLDER TREE
            sidebar_tree: {
                let mut tree = crate::app::state::sidebar_tree_state::SidebarTreeState::new(
                    directory_cache.clone(),
                );
                tree.set_show_hidden(show_hidden_files);
                tree
            },

            // MILLER'S COLUMNS (ancestor-column listing cache)
            miller_columns: crate::app::miller_columns_state::MillerColumnsState::new(),
            columns: crate::app::column_state::ColumnState::new(column_preferences),

            scroll_request: crate::app::state::ScrollRequest::None,

            // GLOBAL SEARCH
            global_search: {
                let mut search = GlobalSearchState::new(global_search_tx, global_search_res_rx);
                search.engine = global_search_engine;
                search.view = global_search_view;
                search
            },
            initial_indexing_notice:
                crate::app::initial_indexing_notice::InitialIndexingNotice::new(
                    initial_indexing_notice_generation,
                ),
            folder_size_notice: crate::app::folder_size_notice::FolderSizeNotice::new(),

            // FILE OPERATION WORKER/TRACKING
            file_operation_state: build_file_operation_state(
                copy_runtime,
                file_op_tx,
                file_op_res_rx,
                extraction_progress,
                extraction_cancel,
                compression_sender,
                conversion_sender,
                compression_progress,
                compression_cancel,
                disk_cache_invalidation_tx,
                prefetch_tx,
                idle_warmup_tx,
                pending_deletions,
            ),

            cleanup_state: crate::app::cleanup_state::CleanupState::with_persisted(
                cleanup_age_hours,
                cleanup_delete_mode,
                cleanup_history,
            ),
            recycle_bin_repair_state: Default::default(),

            // BULK THUMBNAIL SCAN
            bulk_thumbnail_scanning,
            bulk_thumbnail_was_scanning: false,
            bulk_thumbnail_total,
            bulk_thumbnail_completed,
            bulk_thumbnail_session,
            bulk_thumbnail_progress,

            // Media keyboard debounce
            last_media_key_press: std::time::Instant::now(),

            // INACTIVITY RECOVERY: Window focus tracking
            was_focused: true,
            focus_lost_at: None,
            background_memory_trim_active: false,
            background_memory_trim_pending: false,
            background_memory_trim_success_baseline: 0,
            background_memory_trim_last_stable_working_set_bytes: 0,
            was_backgrounded: false,
            background_memory_diagnostic_last_log: Instant::now(),
        };

        crate::infrastructure::windows::system_tray::session_exit::initialize(
            app.app_state_db.clone(),
            ctx.clone(),
        );

        // Spawn tooltip background worker for async metadata/thumbnail loading (P0-02/P0-03)
        app.global_search
            .spawn_tooltip_worker(disk_cache.clone(), &ctx);
        app.global_search.spawn_tagged_results_worker(&ctx);
        app.start_initial_indexing_notice();

        // Pre-set custom composed folder icon on cache_manager (used by grid/list bridges)
        {
            let (pixels, width, height) = custom_folder_icon;
            app.cache_manager
                .set_folder_icon(&ctx, &pixels, width, height);
        }

        crate::ui::icon_pack::remember(&ctx, app.icon_style(), icon_areas);
        if folder_appearance != crate::domain::folder_appearance::FolderAppearance::Original {
            app.apply_folder_appearance(&ctx);
        } else if icon_pack.is_custom() {
            app.push_folder_icon(&ctx);
        }
        crate::ui::list_stripes::remember(&ctx, list_stripes_enabled);
        crate::ui::media_previews::remember(&ctx, show_thumbnails, show_folder_previews);
        crate::ui::date_age_colors::remember(&ctx, date_age_colors);
        crate::ui::drive_usage_colors::remember(&ctx, drive_usage_colors);
        crate::ui::file_type_colors::remember(&ctx, &app.file_type_colors);
        if always_on_top {
            crate::ui::always_on_top::apply(&ctx, true);
        }
        crate::ui::clipboard_feedback::remember(&ctx, clipboard_highlights);

        // Apply folder lock for the initial folder (if it has one saved)
        app.apply_folder_lock_if_present();

        if let Some(session) = saved_tab_session.as_ref() {
            session.restore_panel_tabs(&mut app);
        }

        // Restore the active workspace's split state after all runtime fields
        // exist. Session panel tabs carry both panes and their active indices;
        // legacy preferences remain a fallback for sessions written by older
        // versions that only saved one inactive path.
        let has_saved_panel_tabs = app.tab_manager.active().dual_panel_tabs.is_some();
        if app.tab_manager.active().dual_panel_enabled {
            app.view_mode = app.tab_manager.active().view_mode;
            app.dual_panel_active = app.tab_manager.active().dual_panel_active;
            app.layout.dual_panel_split_ratio = app
                .tab_manager
                .active()
                .dual_panel_split_ratio
                .clamp(0.2, 0.8);
            if let Some(widths) = app
                .tab_manager
                .active()
                .dual_panel_active_list_column_widths
            {
                widths.apply_to_layout(&mut app.layout);
            }
            app.dual_panel_enable_for_restore();

            if !has_saved_panel_tabs {
                if saved_dual_panel_active == crate::app::dual_panel::ActivePanel::Right {
                    app.dual_panel_switch_active_for_restore();
                }
                if let Some(inactive_path) = saved_dual_panel_inactive_path {
                    let inactive_path = if is_valid_startup_folder_path(&inactive_path) {
                        inactive_path
                    } else {
                        COMPUTER_VIEW_ID.to_string()
                    };
                    app.with_inactive_panel(|app| {
                        let is_computer =
                            inactive_path == crate::domain::special_paths::COMPUTER_VIEW_ID;
                        let inactive_tag_id =
                            crate::domain::special_paths::tag_id_from_view_path(&inactive_path);
                        app.navigation_state.current_path = inactive_path.clone();
                        app.navigation_state.path_input = inactive_path;
                        app.navigation_state.is_computer_view = is_computer;
                        app.navigation_state.is_recycle_bin_view = false;
                        app.active_tag_filter = inactive_tag_id;
                        app.view_mode = saved_dual_panel_inactive_view_mode;
                        app.loaded_path.clear();
                    });
                }
            }
        }

        if app.diagnostic_mode && !crate::infrastructure::diagnostic_logger::is_enabled() {
            app.set_diagnostic_mode(true);
        } else if diagnostic_mode_needs_persist {
            app.save_preferences();
            app.force_save_preferences();
        }

        // Populate the modified hint for the initial folder so the preview panel
        // shows the correct "Data modificada" immediately on startup, even if the
        // folder was never visited in the previous session (e.g. pinned shortcuts).
        // This runs once at startup (not in the render loop), so it is safe.
        if !is_computer_view_initial && !is_virtual_path(&initial_path) {
            let dest = std::path::PathBuf::from(&initial_path);
            if let Ok(meta) = std::fs::metadata(&dest) {
                if let Ok(modified_time) = meta.modified() {
                    if let Ok(duration) = modified_time.duration_since(std::time::UNIX_EPOCH) {
                        let secs = duration.as_secs();
                        if secs > 0 {
                            app.current_folder_modified_hint = Some((dest.clone(), secs));
                        }
                    }
                }
                if let Ok(created_time) = meta.created() {
                    if let Ok(duration) = created_time.duration_since(std::time::UNIX_EPOCH) {
                        let secs = duration.as_secs();
                        if secs > 0 {
                            app.current_folder_created_hint = Some((dest, secs));
                        }
                    }
                }
            }
        }

        if let Some(path) = startup_folder_path {
            app.open_integrated_folder_in_new_context(&path);
        }
        app.auto_reveal_active_tab();

        // Log GPU adapter info to file for diagnostics (works without console).
        if let Some(render_state) = &cc.wgpu_render_state {
            let info = render_state.adapter.get_info();
            #[cfg(target_os = "windows")]
            if let Some(window) = cc.winit_window() {
                crate::infrastructure::windows::window_subclass::configure_live_resize(
                    window,
                    info.backend,
                    render_state.target_format,
                );
            }
            app.active_gpu_backend = format!("{:?}", info.backend);
            app.active_gpu_device = format!("{} ({:?})", info.name, info.device_type);
            let has_console = {
                #[cfg(target_os = "windows")]
                {
                    use std::os::windows::io::AsRawHandle;
                    let h = std::io::stderr().as_raw_handle() as usize;
                    h != 0 && h != usize::MAX
                }
                #[cfg(not(target_os = "windows"))]
                {
                    true
                }
            };
            let diag = format!(
                "GPU: {} ({:?})\nBackend: {:?}\nDriver: {} {}\nHas console: {}\nExe: {:?}\nCWD: {:?}\nTimestamp: {:?}\n",
                info.name,
                info.device_type,
                info.backend,
                info.driver,
                info.driver_info,
                has_console,
                std::env::current_exe().ok(),
                std::env::current_dir().ok(),
                std::time::SystemTime::now(),
            );
            log::info!("[GPU] {}", diag.trim());
            #[cfg(target_os = "windows")]
            if info.backend == eframe::wgpu::Backend::Vulkan {
                crate::gpu_backend::make_root_window_opaque(cc, "Vulkan");
            }
            if info.backend == eframe::wgpu::Backend::Dx12 && !render_state.root_alpha.supported() {
                // An HWND swapchain or disabled transparent backbuffer also
                // makes the floating preview's shadow padding opaque.
                crate::ui::tab_drag_preview::clip_to_tab_shape();
            }
        } else {
            app.active_gpu_backend = "glow".to_string();
            if let Some(gl) = &cc.gl {
                // GL_RENDERER reports the GPU renderer used by the active OpenGL context.
                use eframe::glow::HasContext as _;
                app.active_gpu_device = unsafe { gl.get_parameter_string(eframe::glow::RENDERER) }
                    .trim()
                    .to_string();
            }
            #[cfg(target_os = "windows")]
            crate::gpu_backend::make_root_window_opaque(cc, "Glow");
            // Glow's present path may ignore the preview's alpha (black box).
            crate::ui::tab_drag_preview::clip_to_tab_shape();
        }
        app.gpu_cross_adapter_display =
            crate::gpu_backend::log_display_adapter_topology(cc, &app.active_gpu_device);
        #[cfg(target_os = "windows")]
        {
            crate::infrastructure::windows::window_subclass::set_cross_adapter_presentation(
                app.gpu_cross_adapter_display.is_some(),
            );
            app.gpu_single_adapter =
                crate::infrastructure::windows::gpu_topology::hardware_adapter_count() == Some(1);
        }
        // With a single GPU every option resolves to it, so the disabled list
        // shows (and the next save stores) Automatic instead of a stale choice.
        if app.gpu_single_adapter {
            app.video_gpu_preference =
                crate::ui::components::mpv::video_gpu::VideoGpuPreference::Automatic;
        }
        app.video_gpu_preference.set_current();
        if let Some(render_state) = &cc.wgpu_render_state {
            let info = render_state.adapter.get_info();
            if crate::gpu_backend::vulkan_presents_by_copy(info.backend, info.vendor) {
                log::warn!(
                    "[GPU] Vulkan on an Intel GPU: windowed frames are presented by GDI copy; the main window is composed as opaque so DWM keeps up"
                );
            }
        }

        app.log_memory_snapshot("post-init");

        if app.is_opengl_backend() {
            if app.uses_opengl_specific_performance_policy() {
                log::info!(
                    "[GPU] OpenGL backend detected — applying conservative upload throttling to prevent UI freezes (synchronous texture uploads)"
                );
            } else {
                log::info!(
                    "[GPU] OpenGL backend detected — OpenGL-specific performance policy disabled"
                );
            }
        }

        app
    }
}
