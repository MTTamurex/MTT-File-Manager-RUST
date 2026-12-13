use super::{Category, Command, CommandSpec, SettingsIcon, ShortcutAction};

pub(super) const CATEGORY: Category = Category {
    key: "command_palette.tools",
    commands: &[
        spec!(Settings, "settings", Settings, OpenSettings),
        spec!(DiskAnalysis, "disk_analysis", DiskAnalysis),
        spec!(OpenTerminal, "open_terminal", Terminal),
        spec!(OpenTerminalAdmin, "open_terminal_admin", Terminal),
        spec!(ExportListing, "export_listing", Export),
        spec!(CleanupDrive, "cleanup_drive", Zap),
        spec!(ManageTags, "manage_tags", Tag),
        spec!(BulkThumbnails, "bulk_thumbnails", Image),
        spec!(MapNetworkDrive, "map_network_drive", Drive),
        spec!(DisconnectNetworkDrive, "disconnect_network_drive", Drive),
        spec!(AddNetworkLocation, "add_network_location", FolderNew),
        #[cfg(feature = "online-updates")]
        spec!(CheckUpdates, "check_updates", Refresh),
    ],
};
