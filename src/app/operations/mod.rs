//! Application operations split into focused modules.
//!
//! Each module handles a specific area of functionality:
//! - `file_ops`: File deletion, creation, renaming
//! - `clipboard_ops`: Copy, cut, paste operations
//! - `navigation`: Path navigation and history
//! - `folder_loading`: Async folder scanning and filtering
//! - `drive_refresh`: Drive discovery and capacity refresh coordination
//! - `view_setup`: Computer view, recycle bin view setup
//! - `recycle_bin_ops`: Recycle bin specific operations
//! - `tabs`: Tab synchronization
//! - `watcher`: File system watcher management
//! - `preferences`: Save/load user preferences
//! - `thumbnails`: Thumbnail loading requests
//! - `icons`: Icon loading and caching
//! - `metadata`: Media metadata handling
//! - `selection`: Selection state management
//! - `context_menu`: Context menu population
//! - `window`: Window handle management
//! - `message_handler`: Async message processing
//! - `external_open`: "Open in main app" requests from child processes
//! - `ui_rendering`: Rendering functions for file lists
//! - `trait_impls`: Implementation of UI traits for App

mod archive_activation;
mod association_icons;
mod batch_rename_selection;
mod bulk_thumbnail_scan;
pub mod cleanup_ops;
mod clipboard_file;
pub mod clipboard_ops;
pub mod compression;
pub mod context_menu;
pub mod default_file_manager;
pub mod disk_analysis;
pub mod drag_drop;
pub mod drive_health;
pub mod drive_refresh;
mod drive_removal;
pub mod dual_panel_ops;
pub mod external_open;
mod extract_all;
pub mod file_hash;
pub(crate) mod file_operation_policy;
pub mod file_ops;
pub mod folder_access;
mod folder_group_ops;
pub mod folder_loading;
pub mod folder_lock_ops;
mod folder_size_availability;
mod folder_timestamps;
pub mod global_search;
pub mod icons;
pub mod image_conversion;
mod interface_actions;
pub mod message_handler;
pub mod metadata;
pub(crate) mod move_to;
pub mod navigation;
pub(crate) mod network_drive_dialog;
pub(crate) mod network_location_wizard;
pub(crate) mod network_locations;
mod new_tab;
pub mod panel_tab_ops;
pub mod pinned_folder_ops;
pub(crate) mod pinned_tab_navigation;
pub mod preferences;
mod preview_lifecycle;
mod preview_switch_ops;
mod properties_windows;
pub(crate) mod quick_access_ops;
pub mod rectangle_selection;
pub mod recycle_bin_ops;
pub mod recycle_bin_repair_ops;
pub mod selection;
mod selection_size;
pub(crate) mod shelf_ops;
mod shell_shortcut;
pub mod shutdown;
mod sidebar_tree;
mod subtree_search;
pub(crate) mod system_tray;
mod tab_actions;
pub mod tabs;
pub mod tag_ops;
pub mod thumbnails;
pub mod trait_impls;
pub mod ui_rendering;
mod undo_ops;
mod view_mode;
pub mod view_setup;
pub mod watcher;
pub mod window;
