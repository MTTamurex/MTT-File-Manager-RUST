//! A metadata-only snapshot of what the palette may run; the renderer never touches files.
use super::{disk_analysis, file_actions};
use crate::app::ImageViewerApp;
use crate::domain::file_entry::GroupMode;
use crate::domain::folder_lock::FolderLockScope;
use crate::tabs::{
    actions::{close_candidates, valid_move},
    TabAction,
};
use std::path::Path;

mod rules;

pub(crate) use rules::disabled_reason;

#[derive(Default)]
pub(crate) struct CommandContext {
    pub can_add_tab: bool,
    pub tab_pinned: bool,
    pub has_closed_tabs: bool,
    pub can_undo: bool,
    pub undo_waits_for_operation: bool,
    pub has_other_tabs: bool,
    pub can_detach_tab: bool,
    pub can_move_tab_left: bool,
    pub can_move_tab_right: bool,
    pub can_close_tabs_left: bool,
    pub can_close_tabs_right: bool,
    /// `Some(true)` when the current folder is pinned; `None` when it cannot be pinned.
    pub quick_access_pinned: Option<bool>,
    pub can_back: bool,
    pub can_forward: bool,
    pub can_up: bool,
    pub view_locked: bool,
    pub can_lock: bool,
    pub can_lock_tree: bool,
    /// Scope of the lock set on this exact folder (not inherited).
    pub local_lock: Option<FolderLockScope>,
    pub can_toggle_hidden: bool,
    pub is_computer_view: bool,
    pub is_recycle_bin_view: bool,
    pub grouped: bool,
    pub has_items: bool,
    pub has_selection: bool,
    pub can_create_folder: bool,
    pub can_rename: bool,
    pub can_properties: bool,
    pub can_preview_selected: bool,
    pub can_copy: bool,
    pub can_cut: bool,
    pub can_move_to: bool,
    pub can_compress: bool,
    pub can_open_with: bool,
    pub can_copy_path: bool,
    pub can_open_item_location: bool,
    pub can_create_shortcut: bool,
    pub has_clipboard_files: bool,
    pub can_paste: bool,
    pub can_delete: bool,
    pub can_empty_recycle_bin: bool,
    pub can_open_terminal: bool,
    pub can_export_listing: bool,
    pub disk_analysis_drive: Option<char>,
    pub tag_filter_active: bool,
    pub can_repair_recycle_bin: bool,
    pub can_hash_file: bool,
    pub can_folder_size: bool,
    pub can_cleanup: bool,
    pub can_bulk_thumbnails: bool,
    pub network_drive_dialog_open: bool,
    pub network_location_wizard_open: bool,
    pub can_disconnect_network_drive: bool,
    #[cfg(feature = "online-updates")]
    pub can_check_updates: bool,
}

impl CommandContext {
    pub fn from_app(app: &ImageViewerApp) -> Self {
        let has_selection = app.selected_file.is_some() || !app.multi_selection.is_empty();
        let paths = file_actions::selected_paths(app);
        let supported_targets = file_actions::supported_targets(&paths);
        let can_copy = supported_targets && app.can_copy_from_current_location();
        let can_move = supported_targets && app.can_delete_with_shell_paths(&paths);
        let in_archive_namespace = app.current_location_is_archive_namespace();
        let has_clipboard_files = app.clipboard.has_content();
        let nav = &app.navigation_state;
        let current = nav.current_path.as_str();
        let tabs = &app.tab_manager;
        let active = tabs.active_tab;
        let closable =
            |action| !close_candidates(&tabs.tabs, active, action, |tab| tab.pinned).is_empty();
        let single = (paths.len() == 1).then(|| paths[0].as_path());
        // Classify the actual target. The focused entry usually is it and may sit outside
        // `items` (Miller ancestor columns, filtered rows); scan the listing only otherwise.
        let single_entry = single.and_then(|path| match app.selected_file.as_ref() {
            Some(item) if item.path == path => Some(item),
            _ => app.items.iter().find(|item| item.path == path),
        });
        let drive_root = disk_analysis::current_drive_root(app);
        let target_drive =
            disk_analysis::target_drive_root(Path::new(current), &app.multi_selection);
        // The details panel only shows (and hashes) the focused entry.
        let panel_entry = single_entry.filter(|item| {
            app.selected_file
                .as_ref()
                .is_some_and(|f| f.path == item.path)
        });
        let single_file = single_entry.is_some_and(|item| !item.is_dir);
        let movable = |gap| valid_move(&tabs.tabs, active, gap, |tab| tab.pinned);
        // Recycled items are physical $R files: only Restore and delete may touch them.
        let outside_recycle_bin = !nav.is_recycle_bin_view;
        let lockable = crate::app::operations::folder_lock_ops::is_lockable_view_path(current);
        let local_lock = app
            .folder_locks
            .local
            .get(current)
            .map(|view| view.scope)
            .filter(|scope| scope.is_locked());
        let lock_inherited = app.current_folder_locked && local_lock.is_none();
        Self {
            can_add_tab: tabs.can_add_tab(),
            tab_pinned: tabs.active().pinned,
            has_closed_tabs: tabs.has_closed_tabs(),
            can_undo: app.can_undo_last_operation(),
            undo_waits_for_operation: app.undo_waits_for_operation(),
            has_other_tabs: tabs.tabs.len() > 1,
            can_detach_tab: app.command_palette.multiple_instances_allowed,
            can_move_tab_left: active > 0 && movable(active - 1),
            can_move_tab_right: active + 1 < tabs.tabs.len() && movable(active + 2),
            can_close_tabs_left: closable(TabAction::CloseLeft),
            can_close_tabs_right: closable(TabAction::CloseRight),
            quick_access_pinned: crate::tabs::quick_access::tab_quick_access_action(
                &app.resolve_network_location_path(Path::new(current))
                    .to_string_lossy(),
                &app.pinned_folders,
            )
            .map(|action| action == TabAction::UnpinQuickAccess),
            can_back: app.can_go_back(),
            can_forward: app.can_go_forward(),
            can_up: app.can_go_up(),
            view_locked: app.current_folder_locked,
            can_lock: lockable && !lock_inherited,
            can_lock_tree: lockable
                && !lock_inherited
                && !crate::domain::special_paths::is_virtual_path(current),
            local_lock,
            can_toggle_hidden: !nav.is_computer_view && !nav.is_recycle_bin_view,
            is_computer_view: nav.is_computer_view,
            is_recycle_bin_view: nav.is_recycle_bin_view,
            grouped: app.effective_group_mode() != GroupMode::None,
            has_items: !app.items.is_empty(),
            has_selection,
            can_preview_selected: app.can_open_selected_preview(),
            can_copy,
            can_cut: can_copy && can_move && !in_archive_namespace,
            can_move_to: outside_recycle_bin
                && supported_targets
                && !in_archive_namespace
                && app.can_move_paths_to_folder(&paths),
            can_compress: supported_targets
                && !in_archive_namespace
                && !nav.is_computer_view
                && !nav.is_recycle_bin_view,
            can_open_with: outside_recycle_bin
                && single_file
                && !in_archive_namespace
                && app.native_hwnd.is_some(),
            can_copy_path: has_selection && outside_recycle_bin,
            can_open_item_location: outside_recycle_bin
                && single
                    .and_then(Path::parent)
                    .is_some_and(|parent| parent != Path::new(current)),
            can_create_shortcut: single.is_some()
                && supported_targets
                && app.can_create_folder_in_current_location(),
            has_clipboard_files,
            can_paste: has_clipboard_files && app.can_paste_into_current_location(),
            can_delete: can_move && !in_archive_namespace,
            can_empty_recycle_bin: app.can_empty_recycle_bin(),
            can_open_terminal: !in_archive_namespace
                && Path::new(current).is_absolute()
                && !crate::domain::special_paths::is_virtual_path(current)
                && crate::domain::network_path::unc_server_name(current).is_none(),
            can_export_listing: crate::app::folder_export_state::available(app),
            disk_analysis_drive: target_drive.as_deref().and_then(|root| {
                disk_analysis::analyzer_drive(root, |root| app.drive_state.cached_drive_info(root))
            }),
            tag_filter_active: app.active_tag_filter.is_some()
                || crate::domain::special_paths::tag_id_from_view_path(current).is_some(),
            can_repair_recycle_bin: app.can_repair_recycle_bin(),
            can_hash_file: panel_entry.is_some_and(crate::app::file_hash::can_hash_file),
            can_folder_size: panel_entry.is_some_and(|item| {
                item.is_dir
                    && item.drive_info.is_none()
                    && !crate::domain::special_paths::is_virtual_path(&item.path.to_string_lossy())
                    // Drives with folder sizes off refuse the request without feedback.
                    && crate::infrastructure::folder_size_policy::sizes_available(&item.path)
            }) && outside_recycle_bin
                && !in_archive_namespace,
            can_cleanup: app
                .command_palette
                .cleanup_available_for(target_drive.as_deref())
                && !app.cleanup_state.is_active(),
            can_bulk_thumbnails: !nav.is_computer_view
                && !crate::domain::special_paths::is_virtual_path(current)
                && crate::ui::media_previews::thumbnails_enabled(&app.ui_ctx)
                && !app.bulk_thumbnail_scan_busy(),
            network_drive_dialog_open: app.network_drive_dialog_pending(),
            network_location_wizard_open: app.network_location_wizard_pending(),
            can_disconnect_network_drive:
                crate::app::operations::network_drive_dialog::can_disconnect_network_drive(
                    drive_root.as_deref(),
                    drive_root.as_ref().and_then(|root| {
                        app.drive_state
                            .cached_drive_info(&root.to_string_lossy())
                            .map(|info| info.drive_type)
                    }),
                ),
            #[cfg(feature = "online-updates")]
            can_check_updates: !app.updates.checking,
            can_create_folder: app.can_create_folder_in_current_location(),
            can_rename: if app.multi_selection.len() > 1 {
                app.can_batch_rename()
            } else {
                app.selected_file.as_ref().is_some_and(|item| {
                    item.drive_info.is_none() && app.can_rename_path(&item.path)
                })
            },
            can_properties: has_selection
                && app.native_hwnd.is_some()
                && !nav.is_recycle_bin_view
                && !in_archive_namespace,
        }
    }
}
