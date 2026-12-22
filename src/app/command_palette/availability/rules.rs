use super::CommandContext;
use crate::app::command_palette::catalog::Command;
use crate::domain::folder_lock::FolderLockScope;

const UNAVAILABLE: &str = "command_palette.unavailable";

pub(crate) fn disabled_reason(command: Command, context: &CommandContext) -> Option<&'static str> {
    use Command::*;
    let unavailable = |blocked: bool| blocked.then_some(UNAVAILABLE);
    match command {
        NewTab | ReopenTab | DuplicateTab if !context.can_add_tab => {
            Some("command_palette.tab_limit")
        }
        CloseTab if context.tab_pinned => Some("command_palette.pinned_tab"),
        ReopenTab if !context.has_closed_tabs => Some("command_palette.no_closed_tabs"),
        Undo if !context.can_undo => Some("undo.nothing_to_undo"),
        Undo if context.undo_waits_for_operation => Some("undo.wait_for_operation"),
        NextTab | PreviousTab | MoveTabLeft | MoveTabRight | DetachTab
            if !context.has_other_tabs =>
        {
            Some("command_palette.single_tab")
        }
        DetachTab if !context.can_detach_tab => Some("command_palette.multiple_instances_required"),
        MoveTabLeft => unavailable(!context.can_move_tab_left),
        MoveTabRight => unavailable(!context.can_move_tab_right),
        CloseTabsLeft => unavailable(!context.can_close_tabs_left),
        CloseTabsRight => unavailable(!context.can_close_tabs_right),
        Back if !context.can_back => Some("command_palette.no_history"),
        Forward if !context.can_forward => Some("command_palette.no_history"),
        Up if !context.can_up => Some("command_palette.no_parent"),
        GoComputer => unavailable(context.is_computer_view),
        GoRecycleBin => unavailable(context.is_recycle_bin_view),
        ClearTagFilter => unavailable(!context.tag_filter_active),
        PinQuickAccess => unavailable(context.quick_access_pinned != Some(false)),
        UnpinQuickAccess => unavailable(context.quick_access_pinned != Some(true)),
        Grid | Details | Columns | Miller | NextView | PreviousView | SortName | SortDate
        | SortSize | SortType | ReverseSort
            if context.view_locked =>
        {
            Some("command_palette.view_locked")
        }
        SortDate | SortSize | SortType => unavailable(context.is_computer_view),
        GroupNone | GroupName | GroupDate | GroupType | GroupSize | ReverseGroups
            if context.view_locked || context.is_computer_view =>
        {
            Some(if context.view_locked {
                "command_palette.view_locked"
            } else {
                UNAVAILABLE
            })
        }
        ReverseGroups | ExpandGroups | CollapseGroups if !context.grouped => {
            Some("command_palette.no_groups")
        }
        HiddenFiles => unavailable(!context.can_toggle_hidden),
        LockFolder => unavailable(
            !context.can_lock || context.local_lock == Some(FolderLockScope::CurrentFolder),
        ),
        LockFolderTree => unavailable(
            !context.can_lock_tree || context.local_lock == Some(FolderLockScope::Descendants),
        ),
        UnlockFolder => unavailable(context.local_lock.is_none()),
        RestoreFromRecycleBin | EmptyRecycleBin | RepairRecycleBin
            if !context.is_recycle_bin_view =>
        {
            Some("command_palette.recycle_bin_only")
        }
        SelectAll | InvertSelection if !context.has_items => Some("command_palette.no_items"),
        ClearSelection if !context.has_selection => Some("command_palette.no_selection"),
        Rename
        | Properties
        | PreviewSelected
        | Copy
        | Cut
        | Delete
        | DeletePermanently
        | CopyPath
        | MoveTo
        | AddToShelf
        | CompressZip
        | OpenWith
        | OpenItemLocation
        | CreateShortcut
        | RestoreFromRecycleBin
        | FileHash
        | FolderSize
            if !context.has_selection =>
        {
            Some("command_palette.no_selection")
        }
        PreviewSelected if !context.can_preview_selected => {
            Some("command_palette.preview_unavailable")
        }
        EmptyRecycleBin => unavailable(!context.can_empty_recycle_bin),
        RepairRecycleBin => unavailable(!context.can_repair_recycle_bin),
        FileHash => unavailable(!context.can_hash_file),
        FolderSize => unavailable(!context.can_folder_size),
        Copy => unavailable(!context.can_copy),
        Cut => unavailable(!context.can_cut),
        // Recycled items are removed only through the Recycle Bin's permanent delete.
        Delete if context.is_recycle_bin_view => Some(UNAVAILABLE),
        Delete | DeletePermanently => unavailable(!context.can_delete),
        MoveTo => unavailable(!context.can_move_to),
        CopyPath => unavailable(!context.can_copy_path),
        AddToShelf => unavailable(!context.can_copy),
        CompressZip => unavailable(!context.can_compress),
        OpenWith => unavailable(!context.can_open_with),
        OpenItemLocation => unavailable(!context.can_open_item_location),
        CreateShortcut => unavailable(!context.can_create_shortcut),
        Paste if !context.has_clipboard_files => Some("command_palette.clipboard_empty"),
        Paste => unavailable(!context.can_paste),
        CreateFolder => unavailable(!context.can_create_folder),
        Rename => unavailable(!context.can_rename),
        Properties => unavailable(!context.can_properties),
        OpenTerminal | OpenTerminalAdmin => unavailable(!context.can_open_terminal),
        ExportListing => unavailable(!context.can_export_listing),
        CleanupDrive => unavailable(!context.can_cleanup),
        BulkThumbnails => unavailable(!context.can_bulk_thumbnails),
        MapNetworkDrive => unavailable(context.network_drive_dialog_open),
        DisconnectNetworkDrive => {
            unavailable(context.network_drive_dialog_open || !context.can_disconnect_network_drive)
        }
        AddNetworkLocation => unavailable(context.network_location_wizard_open),
        #[cfg(feature = "online-updates")]
        CheckUpdates => unavailable(!context.can_check_updates),
        DiskAnalysis if context.disk_analysis_drive.is_none() => {
            Some("command_palette.disk_analysis_unavailable")
        }
        _ => None,
    }
}
