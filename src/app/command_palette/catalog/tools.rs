use super::{Category, Command, CommandSpec, SettingsIcon, ShortcutAction};

pub(super) const CATEGORY: Category = Category {
    key: "command_palette.tools",
    commands: &[
        spec!(Settings, "settings", Settings, OpenSettings),
        spec!(DiskAnalysis, "disk_analysis", DiskAnalysis),
        spec!(OpenTerminal, "open_terminal", Terminal),
        spec!(OpenTerminalAdmin, "open_terminal_admin", Terminal),
        spec!(ExportListing, "export_listing", Export),
    ],
};
