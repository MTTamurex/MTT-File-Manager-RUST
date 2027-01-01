//! Application state definition.
//!
//! This module defines the `ImageViewerApp` struct, which holds the entire state
//! of the application, including UI state, file lists, worker channels, and configuration.

#[cfg(feature = "notify-watcher")]
use crate::infrastructure::removal_aware_watcher::RemovalAwareWatcher;
use eframe::egui;
use lru::LruCache;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LastInput {
    Mouse,
    Keyboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconRequestOutcome {
    Enqueued,
    Skipped,
    Backpressured,
}

pub enum PendingVideoPlayerAction {
    StandaloneFile {
        path: PathBuf,
        position: f64,
        volume_override: Option<f32>,
    },
    OpticalDisc {
        drive_root: PathBuf,
    },
    Preview {
        path: PathBuf,
        tab_id: usize,
    },
}

use std::collections::{BTreeMap, VecDeque};
// use std::num::NonZeroUsize;
use std::path::PathBuf;
// PERFORMANCE: FxHashSet uses faster hashing for PathBuf keys
use crate::ui::cache::FxHashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use crate::app::default_file_manager_state::DefaultFileManagerSettingsState;
use crate::app::drag_drop_state::{OutboundDragInputGuard, PendingDragMoveConfirmation};
use crate::app::drive_state::DriveState;
use crate::app::dual_panel::{ActivePanel, PanelSnapshot};
use crate::app::file_hash::{FileHashRequest, FileHashResponse, SelectedFileHash};
use crate::app::file_operation_state::FileOperationState;
use crate::app::folder_size_state::FolderSizeState;
use crate::app::global_search_state::GlobalSearchState;
use crate::app::initial_indexing_notice::InitialIndexingNotice;
use crate::app::layout_state::LayoutState;
use crate::app::navigation_state::{NavigationState, QuickAccessPlacement, ThemeMode};
use crate::app::shortcuts::{ShortcutBindings, ShortcutEditorState};
use crate::application::ClipboardManager;
use crate::domain::file_entry::{FileEntry, FoldersPosition, SortMode, ViewMode};
use crate::domain::thumbnail::ThumbnailData;
use crate::infrastructure::app_state_db::AppStateDb;
use crate::infrastructure::directory_cache::DirectoryCache;
use crate::infrastructure::directory_index::DirectoryIndex;
use crate::infrastructure::disk_cache::ThumbnailDiskCache;
use crate::infrastructure::windows as windows_infra;
// use crate::ui::cache::CacheManager;
use crate::ui::components::media_preview::MediaPreview;
use crate::ui::context_menu::ContextMenuState;
use crate::ui::icon_loader::IconLoader;
use crate::ui::svg_icons::SvgIconManager;
use crate::workers::thumbnail::PriorityThumbnailQueue;

use windows::Win32::Foundation::HWND;

pub struct ItemsRebuildResult {
    pub generation: usize,
    pub request_id: usize,
    pub items: Vec<FileEntry>,
    pub total_items: usize,
    pub group_projection: crate::application::grouping::GroupProjection,
    pub signature: ItemsRebuildSignature,
}

pub struct InactiveItemsRebuildResult {
    pub tab_id: usize,
    pub panel: ActivePanel,
    pub generation: usize,
    pub items: Vec<FileEntry>,
    pub total_items: usize,
    pub group_projection: crate::application::grouping::GroupProjection,
    pub signature: ItemsRebuildSignature,
}

const MAX_INACTIVE_ITEMS_REBUILD_SLOTS: usize = 16;

#[derive(Default)]
pub(crate) struct InactiveItemsRebuildRegistry {
    slots: Mutex<std::collections::HashSet<(usize, ActivePanel)>>,
}

impl InactiveItemsRebuildRegistry {
    pub(crate) fn try_begin(&self, tab_id: usize, panel: ActivePanel) -> bool {
        let mut slots = self.slots.lock().unwrap_or_else(|error| error.into_inner());
        let key = (tab_id, panel);
        if slots.contains(&key) || slots.len() >= MAX_INACTIVE_ITEMS_REBUILD_SLOTS {
            return false;
        }
        slots.insert(key)
    }

    pub(crate) fn finish(&self, tab_id: usize, panel: ActivePanel) {
        self.slots
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&(tab_id, panel));
    }

    pub(crate) fn contains(&self, tab_id: usize, panel: ActivePanel) -> bool {
        self.slots
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains(&(tab_id, panel))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.slots
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_empty()
    }
}

#[derive(Clone, PartialEq)]
pub struct ItemsRebuildSignature {
    pub items_revision: u64,
    pub search_query: String,
    pub active_tag_filter: Option<i64>,
    pub tag_assignments_epoch: u64,
    pub sort_mode: SortMode,
    pub sort_descending: bool,
    pub folders_position: FoldersPosition,
    pub group_mode: crate::domain::file_entry::GroupMode,
    pub group_descending: bool,
    pub path: String,
    pub is_computer_view: bool,
    pub is_recycle_bin_view: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderLoadErrorKind {
    AccessDenied,
    NotFound,
    LockedVolume,
    Other,
}

#[derive(Debug, Clone)]
pub struct FolderLoadError {
    pub path: PathBuf,
    pub kind: FolderLoadErrorKind,
    pub message: Option<String>,
    pub(crate) grant_target: Option<crate::infrastructure::windows::folder_access::GrantTarget>,
}

impl FolderLoadError {
    pub fn access_denied(path: PathBuf) -> Self {
        Self {
            grant_target: crate::infrastructure::windows::folder_access::GrantTarget::identify(
                &path,
            )
            .ok(),
            path,
            kind: FolderLoadErrorKind::AccessDenied,
            message: None,
        }
    }

    pub fn not_found(path: PathBuf) -> Self {
        Self {
            path,
            kind: FolderLoadErrorKind::NotFound,
            message: None,
            grant_target: None,
        }
    }

    pub fn locked_volume(path: PathBuf) -> Self {
        Self {
            path,
            kind: FolderLoadErrorKind::LockedVolume,
            message: None,
            grant_target: None,
        }
    }

    pub fn other(path: PathBuf, message: impl Into<String>) -> Self {
        Self {
            path,
            kind: FolderLoadErrorKind::Other,
            message: Some(message.into()),
            grant_target: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct WatcherFsProbeCacheEntry {
    pub file_system: Option<String>,
    pub is_usn: bool,
    pub probed_at: Instant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum LivenessReload {
    None,
    OnReply,
    /// The physical panels already have requests waiting for this reply.
    Queued,
}

/// Keep the worker's original path even when the panels switch focus.
pub(in crate::app) type PendingLivenessProbes = [Option<(PathBuf, LivenessReload)>; 2];

pub(in crate::app) struct PendingWatcherReload {
    pub tab_id: usize,
    pub generation: usize,
    pub path: PathBuf,
    pub requested_at: Instant,
}

/// One independent debounce per physical panel, indexed by ActivePanel.
pub(in crate::app) type PendingWatcherReloads = [Option<PendingWatcherReload>; 2];

#[cfg(feature = "notify-watcher")]
pub struct TimestampedNotifyEvent {
    pub received_at: Instant,
    pub result: notify::Result<notify::Event>,
    /// True when this entry is a coalesced overflow marker synthesized after the
    /// bounded event channel saturated: individual events from the burst were
    /// dropped and the consumer must apply a single debounced reload instead of
    /// processing each event (RDCW overflow semantics).
    pub overflow: bool,
}

#[cfg(feature = "notify-watcher")]
pub struct NotifyWatcherSetupResult {
    pub request_id: u64,
    pub watcher: Option<RemovalAwareWatcher>,
    pub active_watched: bool,
    pub complete: bool,
}

pub struct ImageViewerApp {
    pub navigation_state: NavigationState,
    /// Last known modified timestamp for the currently browsed folder.
    /// Filled at navigation time from the already selected/listed folder entry
    /// to avoid blocking filesystem calls in the render loop.
    pub current_folder_modified_hint: Option<(PathBuf, u64)>,
    /// Last known creation timestamp for the currently browsed folder.
    /// Filled alongside current_folder_modified_hint for the details panel.
    pub current_folder_created_hint: Option<(PathBuf, u64)>,
    /// Cache of known folder modified timestamps by folder path.
    /// Used to preserve "Data modificada" in preview panel across back/forward navigation.
    /// Bounded to 500 entries via LRU eviction to prevent unbounded growth.
    pub folder_modified_hints: lru::LruCache<PathBuf, u64>,
    /// Cache of known folder creation timestamps by folder path.
    pub folder_created_hints: lru::LruCache<PathBuf, u64>,
    /// Coalesced metadata resolution with isolated local/virtual worker queues.
    pub(crate) folder_timestamps: crate::app::folder_timestamp_state::FolderTimestampQueues,
    pub loaded_path: String, // Tracks the last path we actually requested (prevents spam)

    // --- OPTIMIZED THUMBNAIL SYSTEM ---
    pub thumbnail_queue: Arc<PriorityThumbnailQueue>, // UI -> Worker Pool (Priority Queue)
    /// EST-05: shutdown flag for the thumbnail worker fleet (observed by the
    /// deferred-retry loop; the queue itself is shut down via `shutdown()`).
    pub thumbnail_pipeline_shutdown: Arc<AtomicBool>,
    pub image_receiver:
        crossbeam_channel::Receiver<crate::workers::thumbnail::ThumbnailWorkerResult>,
    pub pending_thumbnails: VecDeque<ThumbnailData>, // PERFORMANCE: Buffer for throttled uploads
    pub(in crate::app) paused_thumbnail: Option<Receiver<Option<ThumbnailData>>>,
    /// A RAM hit or a changed viewport during paint can make deferred work eligible.
    pub(crate) thumbnail_uploads_waiting_for_scroll: bool,
    pub(in crate::app) folder_cover_rows: folder_rows::FolderRows,
    /// Shared (item, byte) limits for RAM hits while rendering the two panes.
    pub(crate) dual_panel_upload_limits: Option<(usize, usize)>,
    /// Per-path request epoch used to reject stale in-flight thumbnail results.
    pub thumbnail_request_epochs: std::collections::HashMap<PathBuf, u64>,
    /// Visual sources retained across a watcher-triggered listing reload.
    pub stale_items_snapshot: Option<StaleItemsSnapshot>,

    // File system
    pub items: Arc<Vec<FileEntry>>, // Arc for cheap clone in render loops (60 FPS)

    /// EST-02: bounded persistent pool executing folder-load pipelines
    /// (replaces the previous detached thread-per-navigation).
    pub(crate) folder_load_pool: Arc<crate::app::init_workers::folder_load_pool::FolderLoadPool>,
    pub(super) startup_listings: Option<super::startup_timeline::ListingSubmissions>,

    // Async loading (prevents UI freeze when reading metadata)
    pub file_entry_receiver: Receiver<(usize, Vec<FileEntry>)>,
    pub file_entry_sender: Sender<(usize, Vec<FileEntry>)>,
    pub folder_load_failure_receiver: Receiver<(usize, FolderLoadError)>,
    pub folder_load_failure_sender: Sender<(usize, FolderLoadError)>,
    pub folder_load_error: Option<FolderLoadError>,
    pub folder_access: crate::app::operations::folder_access::FolderAccessState,
    pub(crate) network_location_wizard:
        crate::app::operations::network_location_wizard::NetworkLocationWizardState,
    pub(crate) network_drive_dialog:
        crate::app::operations::network_drive_dialog::NetworkDriveDialogState,
    pub is_loading_folder: bool,
    pub loading_started_at: Instant, // Track when loading started for timeout safety
    pub(crate) recycle_bin_refresh_pending_at: Option<Instant>,
    /// Fingerprint of this account's bin directories when the view last
    /// loaded; a change notification reloads only if it differs.
    pub(crate) recycle_bin_fingerprint: Option<u64>,
    /// A fingerprint being computed, and whether a difference must reload.
    pub(crate) recycle_bin_fingerprint_check:
        Option<(std::sync::mpsc::Receiver<Option<u64>>, bool)>,

    // Async rebuild (filter/sort) to keep UI smooth during heavy loads
    pub items_rebuild_sender: Sender<ItemsRebuildResult>,
    pub items_rebuild_receiver: Receiver<ItemsRebuildResult>,
    pub items_rebuild_request_id: usize,
    pub items_rebuild_in_flight: bool,
    pub inactive_items_rebuild_sender: Sender<InactiveItemsRebuildResult>,
    pub inactive_items_rebuild_receiver: Receiver<InactiveItemsRebuildResult>,
    pub deferred_inactive_items_rebuild_results: VecDeque<InactiveItemsRebuildResult>,
    pub(crate) inactive_items_rebuild_registry: Arc<InactiveItemsRebuildRegistry>,

    pub(crate) preference_writer:
        Option<crate::app::operations::preferences::writer::PreferenceWriter>,
    pub(in crate::app) cover_worker_sender: super::init_workers::CoverRequests,
    pub cover_worker_receiver: Receiver<(PathBuf, Option<PathBuf>)>,
    pub scanned_folders: LruCache<PathBuf, ()>, // Cache: avoids re-scan (LRU bounded)

    // FOLDER PREVIEW WORKER: Native Windows Shell folder previews (sandwich effect)
    pub folder_preview_sender:
        crossbeam_channel::Sender<crate::workers::folder_preview_worker::FolderPreviewRequest>,
    pub folder_preview_receiver: Receiver<crate::workers::folder_preview_worker::FolderPreviewData>,
    /// Suppresses one immediate folder-preview invalidation after a paired
    /// background refresh was already queued for the same folder.
    pub suppress_next_folder_preview_invalidation: FxHashSet<PathBuf>,

    // Cache Manager (unifica texture_cache, icon_cache, loading_set, etc.)
    pub cache_manager: crate::ui::cache::CacheManager,

    // Sorting state
    pub sort_mode: SortMode,
    pub sort_mode_computer: SortMode, // Sort mode for "This PC" view
    pub sort_mode_normal: SortMode,   // Sort mode for normal folder views
    pub sort_descending: bool,        // true = Z-A, Newest, Largest
    pub folders_position: FoldersPosition, // First, Last, Mixed
    pub group_mode: crate::domain::file_entry::GroupMode,
    pub group_descending: bool,
    pub group_projection: Arc<crate::application::grouping::GroupProjection>,
    pub collapsed_groups_by_context: rustc_hash::FxHashMap<
        String,
        rustc_hash::FxHashSet<crate::application::grouping::GroupKey>,
    >,
    pub show_hidden_files: bool, // Show files with FILE_ATTRIBUTE_HIDDEN
    pub show_recycle_bin: bool,  // Show Recycle Bin in Quick Access
    pub show_quick_access: bool, // Show Quick Access
    pub minimize_to_tray: bool,
    pub explorer_preferences: crate::app::explorer_preferences::ExplorerPreferences,
    pub(crate) quick_sort: crate::app::quick_sort::QuickSortPreferences,
    pub startup_location: crate::app::startup_location::StartupLocation,
    pub startup_custom_path: String,
    pub tab_preferences: crate::app::tab_preferences::TabPreferences,
    pub default_file_manager_settings: DefaultFileManagerSettingsState,
    #[cfg(feature = "online-updates")]
    pub(crate) updates: crate::app::update_state::UpdateState,
    pub quick_access_placement: QuickAccessPlacement,
    pub show_tags: bool,               // Show Tags section in sidebar
    pub collapse_quick_access: bool,   // Collapse Quick Access section in sidebar
    pub collapse_cloud_drives: bool,   // Collapse Cloud Drives section in sidebar
    pub collapse_local_disks: bool,    // Collapse Local Disks section in sidebar
    pub collapse_network_drives: bool, // Collapse Network Drives section in sidebar
    pub collapse_network_locations: bool,

    // "Normal" (unlocked) state â€” these track what unlocked folders should use.
    // When a locked folder overrides active settings, these remain unchanged.
    pub sort_descending_normal: bool,
    pub folders_position_normal: FoldersPosition,
    pub view_mode_normal: ViewMode,
    pub group_mode_normal: crate::domain::file_entry::GroupMode,
    pub group_descending_normal: bool,

    // Persistence Layer
    pub disk_cache: Arc<ThumbnailDiskCache>,
    pub app_state_db: Arc<AppStateDb>,
    pub organizer_state: crate::app::organizer_state::OrganizerState,
    pub directory_cache: Arc<DirectoryCache>,
    pub directory_dirty_registry:
        Arc<crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry>,
    pub directory_index: Option<Arc<DirectoryIndex>>,

    // View Mode
    pub view_mode: ViewMode,
    /// Command bar choice for this visit, separate from saved folder locks and Appearance.
    pub(crate) temporary_grid_layout: Option<crate::domain::grid_preferences::ThumbnailLayout>,

    // UI state
    pub drive_state: DriveState,
    pub thumbnail_size: f32, // Zoom: 96-512
    pub selected_item: Option<usize>,
    pub selected_file: Option<FileEntry>,
    pub multi_selection: FxHashSet<PathBuf>,
    pub rectangle_selection_state:
        Option<crate::ui::views::rectangle_selection::RectangleSelectionState>,
    // Internal drag-and-drop state (Explorer-like item move/copy inside file list views)
    pub is_item_dragging: bool,
    pub item_drag_origin: crate::app::drag_drop_state::ItemDragOrigin,
    /// Prevents stale egui pointer state from restarting a drag after the native
    /// OLE loop or another window consumes the mouse-release event.
    pub outbound_drag_input_guard: OutboundDragInputGuard,
    pub stale_item_drag_monitor: crate::app::drag_drop_state::StaleItemDragMonitor,
    pub drag_payload_paths: Vec<PathBuf>,
    pub drag_payload_is_single_directory: bool,
    pub drag_source_folder: Option<PathBuf>,
    pub drag_target_folder: Option<PathBuf>,
    pub drag_hovered_folder: Option<PathBuf>,
    pub drag_source_cross_panel_context: bool,
    /// Cross-panel drop target: set by render_dual_panel when dragging over the inactive panel.
    /// Used as fallback in complete_item_drag when drag_target_folder is None.
    pub drag_cross_panel_target: Option<PathBuf>,
    pub drag_drop_cross_panel_context: bool,
    pub pending_drag_move_confirmation: Option<PendingDragMoveConfirmation>,
    /// Icon pre-loaded when drag starts â€” avoids blocking Shell calls in the render loop.
    pub drag_icon_cache: Option<egui::TextureHandle>,
    pub external_drop_active: bool,
    /// Cursor position in egui points while Windows is dragging files over the window.
    pub external_drop_pointer_pos: Option<egui::Pos2>,
    pub external_drop_inactive_folder: Option<PathBuf>,
    pub selected_thumbnail: Option<egui::TextureHandle>, // Persistent thumbnail for preview panel
    pub selected_gif: Option<crate::ui::components::media_preview::GifPlayer>, // Local GIF for preview panel
    pub defer_preview_work_after_selection: bool,
    pub media_preview: Option<MediaPreview>, // Global media preview (video/image)
    pub media_preview_owner_tab_id: Option<usize>, // Tab that owns the current media preview
    pub video_player_process: Option<std::process::Child>, // Standalone video player process handle
    pub video_player_close_sender: Sender<crate::video_player::PlayerCloseResult>,
    pub video_player_close_receiver: Receiver<crate::video_player::PlayerCloseResult>,
    pub video_player_close_in_progress: bool,
    pub pending_video_player_action: Option<PendingVideoPlayerAction>,
    pub selected_metadata: Option<(PathBuf, windows_infra::MediaMetadata)>,
    pub(in crate::app) metadata_res_receiver: Receiver<crate::app::init_workers::MetadataResponse>,
    pub metadata_cache: LruCache<
        PathBuf,
        (
            crate::domain::file_entry::FileVersion,
            windows_infra::MediaMetadata,
        ),
    >,
    pub(crate) metadata_loading: crate::app::init_workers::MetadataLoading,
    pub cloud_sync_status_refresh_sender: Sender<PathBuf>,
    pub cloud_sync_status_refresh_receiver: Receiver<PathBuf>,
    pub cloud_open_failure_sender: Sender<()>,
    pub cloud_open_failure_receiver: Receiver<()>,
    pub live_file_size_req_sender: Sender<crate::app::live_file_size::LiveFileSizeRequest>,
    pub live_file_size_res_receiver: Receiver<crate::app::live_file_size::LiveFileSizeResponse>,
    pub live_file_size_cache: crate::app::live_file_size::LiveFileSizeCache,
    pub live_file_size_loading: crate::app::live_file_size::ActiveLiveFileSizeRequests,
    pub file_hash_req_sender: Sender<FileHashRequest>,
    pub file_hash_res_receiver: Receiver<FileHashResponse>,
    pub selected_file_hash: Option<SelectedFileHash>,
    pub last_file_hash_selection: Option<PathBuf>,
    pub file_hash_loading: FxHashSet<PathBuf>,
    pub last_metadata_refresh: Instant,
    pub(crate) last_metadata_request: Option<crate::app::operations::metadata::MetadataRequest>,
    pub show_preview_panel: bool,
    /// Whether each auto-hidden sidebar is currently open over the content.
    pub(crate) sidebar_reveal: crate::app::sidebar_autohide::SidebarReveal,

    pub total_items: usize,

    // Search & Navigation (NEW)
    pub all_items: Arc<Vec<FileEntry>>, // Master cache for search
    pub items_revision: u64,
    pub search_query: String, // Search text
    /// The toolbar search also covers subfolders (a search view).
    pub local_search_include_subfolders: bool,
    pub(crate) subtree_search: crate::app::subtree_search_state::SubtreeSearchState,
    pub last_grid_cols: usize, // Memory for vertical navigation (keyboard)
    pub generation: usize,     // Local counter (Main Thread)
    pub current_generation: Arc<AtomicUsize>, // Active folder/preload generation
    /// Worker gate allowing requests from both currently visible physical panes.
    pub thumbnail_generation_gate: Arc<crate::workers::thumbnail::ThumbnailGenerationGate>,
    /// Per-physical-panel cancellation token for folder listing jobs.
    pub folder_load_generation: Arc<AtomicUsize>,
    /// Dirty marker observed at scan submission, before any batches arrived.
    pub(crate) listing_dirty_version: Option<u64>,
    pub ui_ctx: egui::Context, // Reference to UI context for async repaints
    // PERFORMANCE: Throttle list rebuild during streaming
    pub last_items_rebuild: Instant,
    pub pending_items_rebuild: bool,
    pub pending_items_count: usize,
    pub pending_post_load_visual_work: bool,
    /// A newer final rebuild is waiting for this panel's current job to finish.
    pub inactive_final_items_rebuild_pending: bool,
    /// When true, `all_items` will be cleared on the first incoming batch
    /// of the current generation. This allows watcher-triggered reloads to
    /// keep the old items visible until the new generation is ready.
    pub pending_all_items_clear: bool,
    /// Soft reload visual guard: keep `items` rendering the previous complete
    /// listing until the new generation reaches end-of-load.
    pub hold_visible_items_until_load_complete: bool,

    // RENAME STATE
    pub renaming_state: Option<(PathBuf, String)>, // (Path, Editable Text)
    pub focus_rename: bool,                        // Trigger to focus the input

    // BATCH RENAME STATE
    pub batch_rename_state: Option<crate::app::batch_rename::BatchRenameState>,
    /// Items collected for a later copy, move or drag; kept for the session.
    pub shelf: crate::app::shelf_state::ShelfState,
    /// MTT's own Properties windows.
    pub properties_windows: crate::app::properties::PropertiesWindows,
    pub(crate) folder_export: Option<crate::app::folder_export_state::FolderExportState>,

    // SIDEBAR RENAME (inline in sidebar, not in main view)
    /// (drive_path, editable_label) for the inline drive editor.
    pub sidebar_renaming: Option<(String, String)>,
    pub sidebar_rename_focus: bool,
    /// Folder editing is bound to the specific tree row that opened its menu.
    pub sidebar_folder_rename: Option<crate::application::sidebar_tree::SidebarFolderRename>,

    // WATCHER SYSTEM (AUTO-REFRESH)
    // Per-folder notify-based watcher
    #[cfg(feature = "notify-watcher")]
    pub watcher: Option<RemovalAwareWatcher>,
    #[cfg(feature = "notify-watcher")]
    pub notify_watcher_setup_sender: Sender<NotifyWatcherSetupResult>,
    #[cfg(feature = "notify-watcher")]
    pub notify_watcher_setup_receiver: Receiver<NotifyWatcherSetupResult>,
    #[cfg(feature = "notify-watcher")]
    pub notify_watcher_setup_request_id: u64,
    #[cfg(feature = "notify-watcher")]
    pub notify_watcher_setup_pending: bool,
    #[cfg(feature = "notify-watcher")]
    pub notify_watcher_setup_retry_after: Option<Instant>,
    #[cfg(feature = "notify-watcher")]
    pub fs_event_receiver: crossbeam_channel::Receiver<TimestampedNotifyEvent>,
    #[cfg(feature = "notify-watcher")]
    pub fs_event_sender: crossbeam_channel::Sender<TimestampedNotifyEvent>,
    /// EST-01: set when the bounded notify channel saturated and dropped
    /// events. Holds the folder path that was current when the overflow
    /// marker was processed; at most one debounced full reload is applied,
    /// and only while that path is still the current folder.
    #[cfg(feature = "notify-watcher")]
    pub watcher_overflow_reload_for: Option<PathBuf>,
    #[cfg(feature = "notify-watcher")]
    pub watcher_overflow_reload_inactive_for: Option<PathBuf>,
    /// Events buffered while a file operation is in progress, so external
    /// mutations on other folders are not silently dropped.  Drained once
    /// `file_ops_in_progress` returns to zero.  Capped to avoid unbounded
    /// growth on pathological workloads.
    #[cfg(feature = "notify-watcher")]
    pub deferred_fs_events: std::collections::VecDeque<TimestampedNotifyEvent>,
    pub device_event_receiver: Receiver<()>,
    pub last_auto_reload: Instant,
    pub(in crate::app) pending_auto_reload: PendingWatcherReloads,
    pub skip_next_auto_reload: bool, // SMART DELETE: Prevent reload after direct UI update
    /// Drive root the user explicitly navigated to; consumed by the first
    /// locked-volume failure so watcher reloads never re-open the unlock dialog.
    pub pending_unlock_prompt: Option<PathBuf>,
    /// One-shot flag: auto-fit list view column widths to content on the next
    /// list view render. Set after session restore, folder navigation and when
    /// dual panel is disabled so widths match the content and panel size.
    pub pending_list_column_autofit: bool,
    pub watcher_cooldown_until: Option<Instant>,
    /// Background Cloud Files pin operations set this flag when attrib finishes,
    /// so the update loop can trigger a folder reload with fresh sync status.
    pub onedrive_pin_reload_pending: Arc<AtomicBool>,
    /// Adaptive RDCW verification for non-USN filesystems.
    /// Starts in verification mode (slow probing) and escalates to active
    /// polling only when the probe detects drift (RDCW missed events).
    pub watcher_fallback_polling: bool,
    pub watcher_fallback_fs: Option<String>,
    pub watcher_fallback_last_probe: Instant,
    pub watcher_fallback_signature: Option<u64>,
    /// Independent drift probe cadence for the visible inactive dual-panel.
    /// The OS watcher is configured for both panels, but this catches missed
    /// cross-process events without making the inactive panel focused.
    pub dual_panel_inactive_last_probe: Instant,
    /// Per-drive RDCW reliability verdict, learned during the session.
    /// `true` = RDCW confirmed unreliable (drift was detected at least once).
    /// Drives not in this map are still being verified.
    pub rdcw_unreliable_drives: std::collections::HashMap<char, bool>,
    /// Debounced folder mtime recheck: folders whose `modified` timestamp should
    /// be re-read from the filesystem after a short delay.  Windows may not
    /// update a directory's `LastWriteTime` until all file handles inside it
    /// are closed, so the first read right after a CREATE event often returns
    /// the old value.
    ///
    /// Uses a sliding-window debounce: each new event for the same folder
    /// pushes the recheck deadline forward, so rapid-fire events (downloads,
    /// torrent writes) coalesce into a single metadata read + re-sort.
    /// Each entry stores `(path, scheduled_recheck_time)`.
    pub pending_folder_mtime_recheck: Vec<(std::path::PathBuf, Instant)>,
    /// Debounced folder-cover refresh: folders whose composed preview /
    /// persisted cover metadata should be refreshed once the folder stops
    /// receiving rapid watcher events.
    pub(in crate::app) pending_folder_cover_refresh:
        Vec<(PathBuf, Instant, super::init_workers::CoverScan)>,
    /// Bounded, coalescing folder-cover metadata removals, keyed by folder path.
    /// The value stores `(next_attempt, rescan_after_remove)`.
    pub pending_folder_cover_removals: BTreeMap<std::path::PathBuf, (Instant, bool)>,
    /// Timestamp of the last folder-mtime re-sort to enforce a cooldown and
    /// prevent excessive re-sorts during sustained write bursts.
    pub last_folder_mtime_sort: Instant,
    /// Cached filesystem probe metadata per local drive letter.
    /// Avoids repeated `GetVolumeInformationW` cost during frequent watcher reconfiguration.
    pub watcher_fs_probe_cache: std::collections::HashMap<char, WatcherFsProbeCacheEntry>,
    /// Async consistency probe for non-USN drives (avoids blocking UI thread)
    pub consistency_probe_tx:
        Sender<super::init_workers::consistency_probe_worker::ConsistencyProbeRequest>,
    pub consistency_probe_rx:
        Receiver<super::init_workers::consistency_probe_worker::ConsistencyProbeResult>,
    pub(in crate::app) pending_liveness_probes: PendingLivenessProbes,

    // CLIPBOARD (Copy/Cut/Paste)
    pub clipboard: ClipboardManager,

    // CONTEXT MENU STATE
    pub context_menu: ContextMenuState,
    /// Channel to send requests to the shell menu background thread (async extraction).
    pub shell_menu_req_tx:
        std::sync::mpsc::SyncSender<crate::infrastructure::shell_menu_worker::ShellMenuRequest>,
    /// Priority channel reserved for invocation and cancellation.
    pub shell_menu_control_tx:
        std::sync::mpsc::SyncSender<crate::infrastructure::shell_menu_worker::ShellMenuRequest>,
    /// Channel to receive results from the shell menu background thread.
    pub shell_menu_res_rx:
        std::sync::mpsc::Receiver<crate::infrastructure::shell_menu_worker::ShellMenuResponse>,
    /// Latest requested extraction, shared with the worker to skip obsolete queued work.
    pub latest_shell_menu_request_id: std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub pending_shell_menu_invocation_id: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// True only while the STA worker is actively handling a Shell request.
    pub shell_menu_worker_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// True while the background thread is extracting shell items for the active menu.
    pub shell_menu_loading: bool,
    /// Monotonic id used to discard stale async shell-menu responses.
    pub shell_menu_request_id: u64,
    pub open_with_req_tx:
        std::sync::mpsc::SyncSender<crate::infrastructure::open_with_worker::OpenWithRequest>,
    pub open_with_control_tx:
        std::sync::mpsc::SyncSender<crate::infrastructure::open_with_worker::OpenWithRequest>,
    pub open_with_res_rx:
        std::sync::mpsc::Receiver<crate::infrastructure::open_with_worker::OpenWithResponse>,
    pub open_with_loading: bool,
    pub pending_open_with_invocation_id: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// True while the current menu owns worker-side COM contexts.
    pub context_menu_workers_active: bool,

    // SESSION ICON LOADER (avoids creating a new one each frame)
    pub item_icon_loader: IconLoader,

    // OPTIMIZED GIF MANAGER
    pub gif_manager: crate::ui::components::gif_manager::GifManager,

    // ASYNC ICON WORKER (avoids blocking I/O in the render loop)
    pub icon_req_sender: crossbeam_channel::Sender<crate::app::init_workers::IconRequest>,
    pub icon_res_receiver: Receiver<crate::app::init_workers::IconResponse>,
    pub next_icon_request_id: u64,
    pub loading_icons: crate::ui::icon_loader::IconLoadTracker,
    pub loading_extensions: rustc_hash::FxHashMap<String, u64>,
    pub failed_extensions: LruCache<String, Instant>,
    pub failed_icons: crate::ui::icon_loader::IconFailureTracker,

    // NOTIFICATION SYSTEM (toast messages)
    pub notifications: crate::application::NotificationManager,

    /// File operations of this session that Ctrl+Z can reverse.
    pub(crate) undo_history: crate::app::undo_history::UndoHistory,

    /// Pending confirmation for high-risk shell-open sources (UNC/shell namespace).
    /// First attempt warns; second attempt on the same path within a short window confirms.
    pub pending_shell_open_confirmation: Option<(PathBuf, Instant)>,

    // STARTUP OPTIMIZATION: Async Font Loading
    pub(crate) font_loader_rx: Option<Receiver<crate::ui::fonts::selection::LoadedFonts>>,

    // NAVIGATION / ADDRESS BAR (Breadcrumbs vs Edit)
    pub is_address_editing: bool,
    pub show_address_history_menu: bool,
    pub(crate) address_suggestions: crate::app::address_suggestions::AddressSuggestions,

    // SCROLL TO SELECTED (for keyboard navigation)
    pub scroll_to_selected: bool,
    pub selection_anchor: Option<usize>,

    /// Path to select and scroll to after folder reload completes (e.g., after rename)
    pub pending_select_path: Option<PathBuf>,
    /// Recycle Bin items that were selected before a refresh, selected again
    /// as they load.
    pub(crate) pending_recycle_bin_selection: Option<FxHashSet<PathBuf>>,

    // Throttle for keyboard navigation (prevents scroll desync when holding arrow keys)
    pub last_keyboard_nav: Instant,

    // SVG ICON MANAGER
    pub svg_icon_manager: SvgIconManager,

    // LAST INPUT STATE (Strict Hover Control)
    pub last_input: LastInput,

    // Debounce for paste key (keys_down can fire multiple times)
    pub paste_key_debounce: bool,

    // Debounce for Shift+Delete key (GetAsyncKeyState fires multiple frames)
    pub delete_key_debounce: bool,

    // Ignore repeats of an Enter held down in the address bar until its release.
    pub suppress_next_enter_open: bool,

    // One-shot: focus the address bar on the next toolbar render.
    pub address_bar_focus_request: bool,

    // Window handle for native shell interactions
    pub native_hwnd: Option<HWND>,

    // Invisible proxy window used as owner for Shell file-operation dialogs.
    // Prevents the Shell from disabling the app's main window during long
    // or cancelled copy/move/delete operations.
    pub shell_op_proxy_hwnd: Option<HWND>,
    /// Explicit tray-menu exit bypasses the close-to-tray interception.
    pub tray_exit_requested: bool,

    // 3-stage startup: hidden -> maximize/resize -> reveal
    pub startup_tick: usize,
    /// DWM cloak hiding startup geometry changes until the final frame is painted.
    pub(crate) startup_cloak: Option<crate::ui::app::startup_cloak::StartupCloak>,

    // Window/layout persistence and list column widths
    pub layout: LayoutState,

    // TAB SYSTEM
    pub tab_manager: crate::tabs::TabManager,

    // DUAL PANEL (split view)
    pub dual_panel_enabled: bool,
    pub dual_panel_active: ActivePanel,
    pub dual_panel_inactive_state: Option<PanelSnapshot>,
    /// Set while executing code against `dual_panel_inactive_state` via
    /// `with_inactive_panel`. Folder/tag loads in that context must not update
    /// the active panel's shared generation tracker.
    pub in_inactive_panel_context: bool,
    /// Transient render guard set only while drawing the inactive dual panel.
    /// Mouse interactions still work there, but global keyboard navigation
    /// must remain owned by the active panel.
    pub suppress_file_panel_keyboard: bool,

    // FOLDER SIZE CALCULATOR (async for details panel)
    pub folder_size_state: FolderSizeState,

    // RECYCLE BIN CACHE
    pub deletion_date_cache: LruCache<String, String>,

    // PERFORMANCE: Reusable buffers for grid view rendering (avoid per-item allocations)
    pub pending_ops: crate::ui::views::grid_view::PendingOperations,
    pub scroll_predictor: crate::ui::views::grid_view::ScrollPredictor,

    // Scroll offset for manual grid virtualization
    pub scroll_offset_y: f32,
    pub scroll_offset_x: f32,

    // PERFORMANCE: Visible item range for GPU upload prioritization
    // Set by grid/list view each frame; used by upload loop to prioritize on-screen items
    pub visible_index_range: Option<(usize, usize)>,

    // PERFORMANCE: Cached visible paths set to avoid per-frame allocation during scroll
    // Stores the last computed visible paths and the range that generated them
    pub visible_paths_cache: FxHashSet<PathBuf>,
    // Grouped rows can be far apart in `items`. Retain their actual indices
    // alongside the paths used for thumbnail prioritization.
    pub visible_group_paths: Vec<(usize, PathBuf)>,
    pub visible_range_cached: Option<(usize, usize)>,

    // PERFORMANCE: Scroll state tracking for adaptive GPU upload throttling
    pub last_scroll_time: Instant,
    pub last_scroll_offset: f32,
    pub frame_time_avg_ms: f32,
    pub frame_time_peak_ms: f32,
    pub last_actual_frame_ms: f32,
    /// Wall-clock entry time of the previous `logic()` pass. Used to measure the
    /// real inter-frame interval, which `stable_dt` deliberately smooths away —
    /// a short hitch caused by the GPU paint/swap phase is otherwise invisible
    /// in the frame metrics.
    pub last_update_enter: Option<Instant>,
    /// Frames sampled by the interval tracker (used to skip startup frames).
    pub frames_tracked: u64,
    /// Frame interval hitches (>= threshold) since the last diagnostic snapshot.
    pub frame_hitches: u64,
    pub frame_hitch_ms_max: f32,
    /// Rate limit for `[PERF] frame hitch` log lines.
    pub last_frame_hitch_log: Option<Instant>,
    /// Wall-clock entry time of the previous `ui()` pass. Measures the real gap
    /// between painted frames, which is what the user perceives as a freeze —
    /// the event loop can keep ticking (`logic()`) while painting is skipped.
    pub last_ui_enter: Option<Instant>,
    /// Wall-clock exit time of the previous `ui()` pass. The interval from this
    /// point to the next `logic()` pass includes renderer presentation and event
    /// loop scheduling, outside the application's measured UI code.
    pub last_ui_exit: Option<Instant>,
    /// Viewport visibility/focus state captured at the previous `ui()` pass.
    /// Used to avoid reporting paint gaps caused by OS occlusion (egui skips
    /// painting entirely while the viewport is hidden) as UI stalls.
    pub last_ui_active: bool,
    pub ui_gap_hitches: u64,
    pub ui_gap_ms_max: f32,
    pub last_ui_gap_log: Option<Instant>,
    pub fps_avg: f32,
    pub upload_budget_ms: f32,
    pub last_upload_budget_update: Instant,
    pub upload_budget_persist_pending: bool,
    pub last_memory_maintenance: Instant,
    pub last_memory_trace_log: Instant,
    pub last_texture_cache_retune: Instant,
    pub last_user_activity: Instant,
    pub(crate) startup_memory_trim: helpers::startup_memory_trim::StartupMemoryTrim,
    /// Idle anchor (latest of user activity / restore) whose idle working-set
    /// trim has already been evaluated; prevents repeated idle wakeups.
    pub(crate) idle_trim_evaluated_for: Option<Instant>,
    /// Deadline and trim success count while a due idle trim still waits for
    /// a blocker to clear (see `idle_memory_trim`).
    pub(crate) idle_trim_retry: Option<(Instant, u64)>,
    /// Focus-loss instant whose first trim already bypassed the throttle.
    pub(crate) unfocused_trim_requested_for: Option<Instant>,
    /// The monitor remains active for the full minimized lifetime. `pending`
    /// tracks whether the current rise still needs a successful trim.
    pub background_memory_trim_active: bool,
    pub background_memory_trim_pending: bool,
    pub background_memory_trim_success_baseline: u64,
    pub background_memory_trim_last_stable_working_set_bytes: u64,
    /// Whether the window was minimized or hidden to the tray last frame.
    pub(crate) was_backgrounded: bool,
    pub background_memory_diagnostic_last_log: Instant,

    // INACTIVITY RECOVERY: Track when app was restored from minimized state
    // Used to throttle heavy operations (watcher events, thumbnail loads) for a few frames
    // after returning from long inactivity, preventing OneDrive-related freezes
    pub last_restore_time: Instant,
    pub minimized_duration_secs: f64,

    // RESTORE BURST MODE: After prolonged idle/minimize, the OS pages out the GPU
    // working set.  Normal adaptive throttling sees slow frames and reduces uploads
    // to 1-2/frame â€” exactly the wrong response.  Burst mode overrides the throttle
    // for a limited window so textures re-populate within ~2-3 seconds.
    pub restore_burst_until: Option<Instant>,

    // PREFERENCES DEBOUNCE: Instead of writing 20+ SQLite rows immediately on every
    // state change (which blocks the UI thread with disk I/O), we set a dirty flag
    // and flush no more than once per second.
    pub preferences_dirty: bool,
    pub(crate) command_bar_visibility_dirty: bool,
    pub(crate) command_bar_layout_dirty: bool,
    pub(crate) quick_sort_dirty: bool,
    pub(crate) window_effects_dirty: bool,
    pub(crate) item_border_colors_dirty: bool,
    pub(crate) reuse_open_tabs_dirty: bool,
    pub(crate) global_search_engine_dirty: bool,
    /// The folder-size setting for unindexed drives changed in this window.
    pub(crate) folder_size_policy_dirty: bool,
    /// Drives without folder sizes when last checked, one bit per letter.
    pub(crate) folder_size_unavailable_drives: u32,
    pub preferences_last_save: Instant,

    // Media player volume â€” session-level (updated on slider/keyboard changes, saved to disk on exit)
    pub session_volume: f32,
    // User-selected theme (Light / Dark / System)
    pub theme_mode: ThemeMode,
    pub(crate) window_effects: crate::domain::window_effects::WindowAppearance,
    pub folder_appearance: crate::domain::folder_appearance::FolderAppearance,
    pub icon_pack: crate::domain::icon_pack::IconPack,
    pub icon_weight: crate::domain::icon_pack::IconWeight,
    pub icon_areas: crate::domain::icon_area::IconAreas,
    pub show_thumbnails: bool,
    pub show_folder_previews: bool,
    pub list_stripes_enabled: bool,
    pub(crate) date_age_colors: crate::ui::date_age_colors::DateAgePreferences,
    pub(crate) drive_usage_colors: crate::ui::drive_usage_colors::DriveUsageColors,
    pub(crate) file_type_colors: crate::ui::file_type_colors::FileTypeColors,
    pub(crate) item_border_colors: crate::ui::item_border_colors::ItemBorderColors,
    pub always_on_top: bool,
    pub(crate) clipboard_highlights: crate::ui::clipboard_feedback::HighlightPreferences,
    pub interface_scale: f32,
    // Last resolved dark state for ThemeMode::System, used to detect OS changes.
    pub system_theme_dark: bool,
    pub last_system_theme_poll: Instant,

    // GPU backend: active backend name (from adapter info, read-only) and user preference
    pub active_gpu_backend: String,
    pub gpu_backend_preference: String,
    pub video_gpu_preference: crate::ui::components::mpv::video_gpu::VideoGpuPreference,
    pub active_gpu_device: String,
    /// Name of the GPU driving the monitor when it differs from the rendering GPU.
    pub gpu_cross_adapter_display: Option<String>,
    /// The system has exactly one hardware GPU, so the GPU preference has no effect.
    pub gpu_single_adapter: bool,
    pub scroll_interpolation_enabled: bool,
    pub diagnostic_mode: bool,
    pub diagnostic_mode_enabled_at: Option<SystemTime>,

    // Configurable keyboard shortcuts
    pub shortcuts: ShortcutBindings,
    pub(crate) submitted_shortcuts: ShortcutBindings,
    pub shortcut_editor: ShortcutEditorState,
    pub(crate) command_palette: crate::app::command_palette::CommandPaletteState,

    // Per-folder locked view preferences
    pub folder_locks: crate::domain::folder_lock::FolderLocks,
    pub current_folder_locked: bool,
    pub(crate) pending_pinned_navigation:
        Option<crate::app::operations::pinned_tab_navigation::PendingNavigation>,

    // Quick Access pinned folders (ordered by position)
    pub pinned_folders: Vec<crate::domain::pinned_folder::PinnedFolder>,
    /// Saved workspace tab groups shown alongside pinned folders.
    pub folder_groups: Vec<crate::domain::folder_group::FolderGroup>,
    /// Automatically reveal the active location in the sidebar folder tree.
    pub auto_expand_folder_tree: bool,
    /// Last location handled by auto-reveal, to keep it event-driven.
    pub auto_reveal_last_path: String,
    /// Last tree owner paired with the path, so equal paths in another tab still sync.
    pub(crate) auto_reveal_last_owner: Option<sidebar_tree_state::reveal::RevealOwner>,
    pub save_group_name: String,
    pub show_save_group_dialog: bool,
    pub(crate) tab_dialog: Option<crate::ui::tab_bar::dialogs::TabDialog>,
    pub(crate) folder_with_selection: Option<crate::ui::components::folder_with_selection::Dialog>,
    pub(crate) extract_all_dialog: Option<crate::ui::components::extract_all::Dialog>,
    pub(crate) pending_extracted_folders: Vec<(crate::app::dual_panel::ActivePanel, String)>,

    // File tags / color labels (persistent metadata keyed by path)
    pub tag_definitions: rustc_hash::FxHashMap<i64, crate::domain::file_tag::FileTag>,
    /// Snapshot of tag IDs in depth-first pre-order: roots ordered by
    /// `(position, name case-insensitive)`, each followed by its subtree.
    /// Rebuilt only when definitions change (create/rename/delete/reparent),
    /// never on assign/unassign or recolor. Consumers resolve the current
    /// `FileTag` by ID so recurring renders avoid clone + lowercase + sort.
    pub sorted_tag_ids: Arc<[i64]>,
    /// User-defined tag order used only by the sidebar.
    pub sidebar_tag_ids: Vec<i64>,
    pub tag_assignments: Arc<rustc_hash::FxHashMap<PathBuf, Vec<i64>>>,
    /// Precomputed case-insensitive view of `tag_assignments` keyed by
    /// `normalize_tag_path_key(path)`. Rebuilt only when `tag_assignments`
    /// mutates; consumed O(1) per visible item per frame by grid/list views.
    pub tag_assignments_normalized: Arc<rustc_hash::FxHashMap<String, Vec<i64>>>,
    pub(crate) tag_path_index: crate::app::operations::tag_ops::path_index::TagPathIndex,
    pub(crate) tag_updates: crate::app::operations::tag_ops::TagUpdates,
    pub(crate) tag_persistence: crate::app::operations::tag_ops::persistence::TagPersistence,
    pub tag_assignments_epoch: u64,
    pub tag_counts: rustc_hash::FxHashMap<i64, usize>,
    /// Distinct-path item count per tag including its whole subtree — the
    /// aggregate a collapsed parent shows in the sidebar. Recomputed from
    /// `tag_assignments` together with `tag_counts`, never per frame.
    pub subtree_tag_counts: rustc_hash::FxHashMap<i64, usize>,
    pub(crate) tag_assignment_gc_sender: Sender<crate::app::operations::tag_ops::TagPathUpdate>,
    pub(crate) tag_assignment_gc_receiver: Receiver<crate::app::operations::tag_ops::TagPathUpdate>,
    pub(crate) pending_tag_view_hides:
        rustc_hash::FxHashMap<usize, std::collections::VecDeque<PathBuf>>,
    /// Async worker state for the focus-restore purge of missing files from
    /// open tag views. Replaces the previous synchronous scan that blocked
    /// the UI thread on a cold NTFS cache.
    pub purge_worker_state: Option<crate::app::operations::tag_ops::purge_worker::PurgeWorkerState>,
    pub active_tag_filter: Option<i64>,
    pub collapse_tags: bool,
    /// Tag IDs whose children are collapsed in the sidebar tree.
    pub sidebar_tags_collapsed: rustc_hash::FxHashSet<i64>,
    pub show_tag_manager: bool,
    pub tag_manager_new_name: String,
    pub tag_manager_new_color: crate::domain::file_tag::TagColor,
    /// Parent selected in the manager's "new tag" form (`None` = root).
    pub tag_manager_new_parent: Option<i64>,
    pub tag_manager_edit_names: rustc_hash::FxHashMap<i64, String>,
    pub tag_manager_delete_confirm: Option<i64>,
    /// Unchecking a parent tag would also remove sub-tags from these paths.
    /// Set while the user confirms the cascade; `None` when no confirmation is open.
    pub pending_tag_cascade: Option<crate::app::operations::tag_ops::PendingTagCascade>,

    // AUTO-TAG (rules that tag items arriving in watched folders)
    pub auto_tag_rules: Vec<crate::domain::auto_tag_rule::AutoTagRule>,
    pub auto_tag_manager: crate::infrastructure::auto_tag::AutoTagManager,
    pub auto_tag_status:
        rustc_hash::FxHashMap<i64, crate::infrastructure::auto_tag::AutoTagRuleStatus>,
    pub auto_tag_new_folder: Option<PathBuf>,
    pub auto_tag_new_tag: Option<i64>,
    pub auto_tag_new_include_subfolders: bool,
    pub auto_tag_delete_confirm: Option<i64>,

    // SIDEBAR FOLDER TREE (hierarchical expand/collapse state)
    pub sidebar_tree: sidebar_tree_state::SidebarTreeState,

    // MILLER'S COLUMNS (ancestor-column directory listing cache)
    pub miller_columns: crate::app::miller_columns_state::MillerColumnsState,
    pub(crate) columns: crate::app::column_state::ColumnState,

    // Explicit scroll request for keyboard navigation
    pub scroll_request: ScrollRequest,

    // GLOBAL SEARCH (via MTT Search Service)
    pub global_search: GlobalSearchState,
    pub(crate) initial_indexing_notice: InitialIndexingNotice,
    pub(crate) folder_size_notice: crate::app::folder_size_notice::FolderSizeNotice,

    // FILE OPERATION WORKER/TRACKING
    pub file_operation_state: FileOperationState,

    // CLEANUP FEATURE (scan → review → delete junk files/folders)
    pub cleanup_state: crate::app::cleanup_state::CleanupState,

    // RECYCLE BIN CHECK AND REPAIR (scan → review → recover or delete)
    pub(crate) recycle_bin_repair_state:
        crate::app::recycle_bin_repair_state::RecycleBinRepairState,

    // BULK THUMBNAIL SCAN
    pub bulk_thumbnail_scanning: Arc<AtomicBool>,
    pub bulk_thumbnail_was_scanning: bool,
    pub bulk_thumbnail_total: Arc<AtomicUsize>,
    pub bulk_thumbnail_completed: Arc<AtomicUsize>,
    pub bulk_thumbnail_session: Arc<AtomicU64>,
    pub bulk_thumbnail_progress: crate::workers::thumbnail::SharedBulkThumbnailProgress,

    // Media keyboard debounce
    pub last_media_key_press: Instant,

    // INACTIVITY RECOVERY: Track window focus for backgroundâ†’foreground detection
    pub was_focused: bool,
    /// Timestamp when the window lost focus (set on focus-lost transition).
    /// Used to measure actual background duration independently of minimize/restore.
    pub focus_lost_at: Option<Instant>,
}

mod folder_rows;
mod helpers;
pub(crate) use helpers::{
    cancel_pending_working_set_trim_for_native_restore, visible_items_for_snapshot,
    THUMBNAIL_SCROLL_SETTLING_DURATION,
};
pub mod sidebar_tree_state;
mod visual_cache;
pub use visual_cache::StaleItemsSnapshot;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollRequest {
    None,
    EnsureVisible(usize),
}
