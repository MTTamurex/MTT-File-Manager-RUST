use crate::infrastructure::app_state_db::AppStateDb;
use crate::ui::cache::FxHashSet;
use lru::LruCache;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{mpsc, Arc};

use super::drive_state::{
    DriveInfoRefreshResult, DriveInfoRefreshTracker, DriveScanResult, DriveState,
};
use super::file_operation_state::FileOperationState;
use super::folder_size_state::{FolderSizeMessage, FolderSizeRequest, FolderSizeState};
use super::layout_state::LayoutState;

fn load_width_pref(app_state_db: &AppStateDb, key: &str, default: f32) -> f32 {
    app_state_db
        .get_preference(key)
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(default)
}

#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn build_layout_state(
    app_state_db: &AppStateDb,
    saved_window_width: f32,
    saved_window_height: f32,
    saved_is_maximized: bool,
    sidebar_left_width: f32,
    sidebar_right_width: f32,
    dual_panel_split_ratio: f32,
    sidebar_quick_access_height: Option<f32>,
    sidebar_drives_height: Option<f32>,
) -> LayoutState {
    LayoutState {
        saved_window_width,
        saved_window_height,
        saved_is_maximized,
        saved_is_minimized: false,
        saved_is_fullscreen: false,
        settings_window_geometry: super::settings_window_geometry::SettingsWindowGeometry::load(
            app_state_db,
        ),
        properties_window_size: app_state_db
            .get_preference(super::properties::SIZE_PREFERENCE_KEY)
            .and_then(|value| serde_json::from_str(&value).ok()),
        sidebar_left_width,
        sidebar_right_width,
        list_col_name_width: load_width_pref(app_state_db, "list_col_name_width", 300.0),
        list_col_date_width: load_width_pref(app_state_db, "list_col_date_width", 170.0),
        list_col_type_width: load_width_pref(app_state_db, "list_col_type_width", 120.0),
        list_col_size_width: load_width_pref(app_state_db, "list_col_size_width", 100.0),
        list_col_onedrive_name_width: load_width_pref(
            app_state_db,
            "list_col_onedrive_name_width",
            300.0,
        ),
        list_col_onedrive_date_width: load_width_pref(
            app_state_db,
            "list_col_onedrive_date_width",
            170.0,
        ),
        list_col_onedrive_type_width: load_width_pref(
            app_state_db,
            "list_col_onedrive_type_width",
            120.0,
        ),
        list_col_onedrive_size_width: load_width_pref(
            app_state_db,
            "list_col_onedrive_size_width",
            100.0,
        ),
        list_col_onedrive_status_width: load_width_pref(
            app_state_db,
            "list_col_onedrive_status_width",
            120.0,
        ),
        list_col_computer_name_width: load_width_pref(
            app_state_db,
            "list_col_computer_name_width",
            300.0,
        ),
        list_col_computer_total_width: load_width_pref(
            app_state_db,
            "list_col_computer_total_width",
            120.0,
        ),
        list_col_computer_free_width: load_width_pref(
            app_state_db,
            "list_col_computer_free_width",
            120.0,
        ),
        dual_panel_split_ratio,
        sidebar_quick_access_height,
        sidebar_drives_height,
        sidebar_drives_heights: Default::default(),
        sidebar_drives_height_before_collapse_all: None,
    }
}

pub(in crate::app) fn build_drive_state(
    disks: Vec<(String, String)>,
    cloud_roots: Vec<crate::domain::cloud_root::CloudRoot>,
    cloud_root_rx: mpsc::Receiver<DriveScanResult>,
    drive_scan_tx: mpsc::Sender<DriveScanResult>,
    drive_scan_rx: mpsc::Receiver<DriveScanResult>,
    drive_info_tx: mpsc::Sender<DriveInfoRefreshResult>,
    drive_info_rx: mpsc::Receiver<DriveInfoRefreshResult>,
) -> DriveState {
    let (drive_health_tx, drive_health_rx) = mpsc::channel();
    let last_drive_bitmask = crate::infrastructure::windows::get_logical_drives_bitmask();
    let now = std::time::Instant::now();
    DriveState {
        disks,
        cloud_roots,
        network_locations: Vec::new(),
        cloud_root_rx: Some(cloud_root_rx),
        last_drive_bitmask_check: now,
        last_drive_full_refresh: now,
        last_drive_bitmask,
        drive_scan_pending: false,
        drive_scan_rx,
        drive_scan_tx,
        drive_info_rx,
        drive_info_tx,
        drive_info_cache: std::collections::HashMap::new(),
        drive_info_cache_epoch: 0,
        drive_health_rx,
        drive_health_tx,
        drive_health_cache: std::collections::HashMap::new(),
        drive_health_pending: std::collections::HashMap::new(),
        drive_health_updated_at: std::collections::HashMap::new(),
        drive_health_failed_at: std::collections::HashMap::new(),
        drive_health_next_request_id: 0,
        drive_health_scheduler: crate::app::drive_state::DriveHealthScheduler::new(),
        optimistically_hidden_drives: std::collections::HashSet::new(),
        drive_info_refresh: DriveInfoRefreshTracker::new(std::time::Instant::now()),
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn build_folder_size_state(
    delete_activity: Arc<crate::infrastructure::delete_engine::activity::DeleteActivity>,
    req_sender: mpsc::Sender<FolderSizeRequest>,
    res_receiver: mpsc::Receiver<FolderSizeMessage>,
    cancel: Arc<AtomicBool>,
    latest_request_id: Arc<AtomicU64>,
    batch_req_sender: mpsc::Sender<crate::app::folder_size_state::BatchSizeRequest>,
    batch_res_receiver: mpsc::Receiver<crate::app::folder_size_state::BatchSizeResult>,
    batch_cancel: Arc<AtomicBool>,
    batch_generation: Arc<AtomicU64>,
) -> FolderSizeState {
    FolderSizeState {
        delete_activity,
        size_sorting: Default::default(),
        selection_size: Default::default(),
        req_sender,
        res_receiver,
        cancel,
        latest_request_id,
        cache: LruCache::new(
            NonZeroUsize::new(500).expect("folder_size cache size must be non-zero"),
        ),
        display_size_cache: LruCache::new(
            NonZeroUsize::new(2000).expect("folder_size display cache size must be non-zero"),
        ),
        content_probe_pending: None,
        loading: FxHashSet::default(),
        active_requests: std::collections::HashMap::new(),
        next_request_id: 0,
        failed_until: std::collections::HashMap::new(),
        service_failures: Default::default(),
        panel_wait_trace: Default::default(),
        panel_stale_cache: LruCache::new(
            NonZeroUsize::new(64).expect("folder_size panel stale cache size must be non-zero"),
        ),
        panel_deferred_revalidation: std::collections::HashMap::new(),
        batch_req_sender,
        batch_res_receiver,
        batch_cancel,
        batch_generation,
        batch_loading: FxHashSet::default(),
        batch_progress: Default::default(),
        batch_request_epochs: Default::default(),
        size_request_started: Default::default(),
        batch_cache: LruCache::new(
            NonZeroUsize::new(2000).expect("folder_size_batch cache size must be non-zero"),
        ),
        pending_revalidation: std::collections::HashMap::new(),
        pending_revalidation_next_deadline: None,
        batch_failure_attempts: std::collections::HashMap::new(),
        batch_invalidation_epoch: std::collections::HashMap::new(),
        batch_invalidation_last_prune: std::time::Instant::now(),
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn build_file_operation_state(
    copy_runtime: Arc<crate::infrastructure::copy_engine::CopyRuntime>,
    file_op_sender: crossbeam_channel::Sender<
        crate::workers::file_operation_worker::FileOperationRequest,
    >,
    file_op_res_receiver: mpsc::Receiver<
        crate::workers::file_operation_worker::FileOperationResult,
    >,
    extraction_progress: crate::infrastructure::archive_extract::SharedExtractionProgress,
    extraction_cancel: crate::infrastructure::archive_extract::ExtractionCancelFlag,
    compression_sender: mpsc::Sender<
        crate::workers::archive_compression_worker::ArchiveCompressionRequest,
    >,
    conversion_sender: mpsc::Sender<
        crate::workers::image_conversion_worker::ImageConversionRequest,
    >,
    compression_progress: crate::infrastructure::archive_create::SharedCompressionProgress,
    compression_cancel: crate::infrastructure::archive_create::CompressionCancelFlag,
    disk_cache_invalidation_sender: mpsc::Sender<
        Vec<crate::app::init_workers::CacheInvalidationEntry>,
    >,
    prefetch_sender: mpsc::Sender<crate::workers::prefetch_worker::PrefetchMessage>,
    idle_warmup_sender: mpsc::Sender<crate::workers::idle_warmup::IdleWarmupMessage>,
    pending_deletions: Arc<dashmap::DashMap<PathBuf, ()>>,
) -> FileOperationState {
    FileOperationState {
        copy_runtime,
        copy_panel: Default::default(),
        file_op_sender,
        file_op_res_receiver,
        extraction_progress,
        extraction_cancel,
        compression_sender,
        conversion_sender,
        compression_progress,
        compression_cancel,
        disk_cache_invalidation_sender,
        prefetch_sender,
        idle_warmup_sender,
        file_ops_in_progress: 0,
        batch_rename_progress: None,
        pinned_cleanup_receiver: None,
        pinned_cleanup_pending: false,
        pending_clipboard_move: None,
        pending_clipboard_cleanup_sequence: None,
        next_clipboard_move_token: 0,
        pending_deletions,
        pending_iso_mount: None,
        mounted_iso_drives: std::collections::HashMap::new(),
        iso_detect_rx: None,
    }
}
