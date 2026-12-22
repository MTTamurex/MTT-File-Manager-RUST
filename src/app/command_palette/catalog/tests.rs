use super::{Command, COMMANDS};

/// Compile-time exhaustive: adding a variant fails here until it is listed.
fn is_listed(command: Command) -> bool {
    use Command::*;
    match command {
        NewTab
        | CloseTab
        | ReopenTab
        | NextTab
        | PreviousTab
        | MoveTabLeft
        | MoveTabRight
        | DuplicateTab
        | CloseTabsLeft
        | CloseTabsRight
        | TogglePinTab
        | SaveTabGroup
        | DetachTab
        | Back
        | Forward
        | Up
        | Refresh
        | Address
        | ExpandFolderTree
        | CollapseFolderTree
        | SyncFolderTree
        | PinQuickAccess
        | UnpinQuickAccess
        | Grid
        | Details
        | Columns
        | Miller
        | NextView
        | PreviousView
        | Preview
        | Sidebar
        | ToggleCommandBar
        | DualPanel
        | HiddenFiles
        | LockFolder
        | LockFolderTree
        | UnlockFolder
        | SortName
        | SortDate
        | SortSize
        | SortType
        | ReverseSort
        | GroupNone
        | GroupName
        | GroupDate
        | GroupType
        | GroupSize
        | ReverseGroups
        | ExpandGroups
        | CollapseGroups
        | GlobalSearch
        | SelectAll
        | ClearSelection
        | InvertSelection
        | Undo
        | CreateFolder
        | Rename
        | Properties
        | Settings
        | PreviewSelected
        | Copy
        | Cut
        | Paste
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
        | EmptyRecycleBin
        | DiskAnalysis
        | OpenTerminal
        | OpenTerminalAdmin
        | ExportListing
        | GoComputer
        | GoRecycleBin
        | ClearTagFilter
        | RepairRecycleBin
        | FileHash
        | FolderSize
        | CleanupDrive
        | ManageTags
        | BulkThumbnails
        | MapNetworkDrive
        | DisconnectNetworkDrive
        | AddNetworkLocation => true,
        #[cfg(feature = "online-updates")]
        CheckUpdates => true,
    }
}

#[test]
fn every_variant_is_declared_in_exactly_one_category() {
    // Every variant of the exhaustive list above; update checks exist only with their feature.
    assert_eq!(
        COMMANDS.len(),
        90 + usize::from(cfg!(feature = "online-updates"))
    );
    for &command in COMMANDS.iter() {
        assert!(is_listed(command));
        let _ = (command.label_key(), command.category_key());
    }
}

#[test]
fn categories_are_contiguous_in_display_order() {
    let mut seen = Vec::new();
    for command in COMMANDS.iter() {
        let category = command.category_key();
        if seen.last() != Some(&category) {
            assert!(!seen.contains(&category), "{category} is split");
            seen.push(category);
        }
    }
}
