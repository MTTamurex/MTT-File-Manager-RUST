use super::{Category, Command, CommandSpec, SettingsIcon, ShortcutAction};

pub(super) const CATEGORY: Category = Category {
    key: "command_palette.navigation",
    commands: &[
        spec!(Back, "back", Back, GoBack),
        spec!(Forward, "forward", Forward, GoForward),
        spec!(Up, "up", Up, GoUp),
        spec!(Refresh, "refresh", Refresh, Refresh),
        spec!(Address, "address", Rename, FocusAddressBar),
        spec!(ExpandFolderTree, "expand_folder_tree", Folders),
        spec!(CollapseFolderTree, "collapse_folder_tree", Folder),
        spec!(SyncFolderTree, "sync_folder_tree", Refresh),
        spec!(PinQuickAccess, "pin_quick_access", Pin),
        spec!(UnpinQuickAccess, "unpin_quick_access", Pin),
        spec!(GoComputer, "go_computer", Display),
        spec!(GoRecycleBin, "go_recycle_bin", RecycleBin),
        spec!(ClearTagFilter, "clear_tag_filter", Tag),
    ],
};
