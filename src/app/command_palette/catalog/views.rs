use super::{Category, Command, CommandSpec, SettingsIcon, ShortcutAction};

pub(super) const CATEGORY: Category = Category {
    key: "command_palette.views",
    commands: &[
        spec!(Grid, "grid", Grid),
        spec!(Details, "details", Table),
        spec!(Columns, "columns", Columns),
        spec!(Miller, "miller", Miller),
        spec!(NextView, "next_view", Forward, NextViewMode),
        spec!(PreviousView, "previous_view", Back, PreviousViewMode),
        spec!(Preview, "preview", Info, TogglePreviewPanel),
        spec!(Sidebar, "sidebar", Sidebar, ToggleLeftSidebar),
        spec!(ToggleCommandBar, "command_bar", Eye, ToggleCommandBar),
        spec!(DualPanel, "dual_panel", DualPanel, ToggleDualPanel),
        spec!(HiddenFiles, "hidden_files", Eye),
        spec!(LockFolder, "lock_folder", Lock),
        spec!(LockFolderTree, "lock_folder_tree", Lock),
        spec!(UnlockFolder, "unlock_folder", Lock),
    ],
};
