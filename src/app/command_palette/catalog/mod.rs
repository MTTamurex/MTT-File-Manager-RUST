//! Command metadata, declared once per category. Execution and availability live elsewhere.
use crate::app::shortcuts::{ShortcutAction, ShortcutBinding, ShortcutBindings};
use crate::ui::components::settings_ui::SettingsIcon;
use std::collections::HashMap;
use std::sync::LazyLock;

/// Declares a command's metadata; `id` builds its `command_palette.*` and `command_help.*` keys.
macro_rules! spec {
    ($command:ident, $id:literal, $icon:ident) => {
        spec!(@build $command, $id, $icon, None)
    };
    ($command:ident, $id:literal, $icon:ident, $shortcut:ident) => {
        spec!(@build $command, $id, $icon, Some(ShortcutAction::$shortcut))
    };
    (@build $command:ident, $id:literal, $icon:ident, $shortcut:expr) => {
        CommandSpec {
            command: Command::$command,
            label_key: concat!("command_palette.", $id),
            help_key: concat!("command_help.", $id),
            icon: SettingsIcon::$icon,
            shortcut: $shortcut,
        }
    };
}

mod arrange;
mod files;
mod navigation;
mod search;
mod selection;
mod tabs;
mod tools;
mod views;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Command {
    NewTab,
    CloseTab,
    ReopenTab,
    NextTab,
    PreviousTab,
    MoveTabLeft,
    MoveTabRight,
    DuplicateTab,
    CloseTabsLeft,
    CloseTabsRight,
    TogglePinTab,
    SaveTabGroup,
    DetachTab,
    Back,
    Forward,
    Up,
    Refresh,
    Address,
    ExpandFolderTree,
    CollapseFolderTree,
    SyncFolderTree,
    PinQuickAccess,
    UnpinQuickAccess,
    GoComputer,
    GoRecycleBin,
    ClearTagFilter,
    Grid,
    Details,
    Columns,
    Miller,
    NextView,
    PreviousView,
    Preview,
    Sidebar,
    ToggleCommandBar,
    DualPanel,
    HiddenFiles,
    LockFolder,
    LockFolderTree,
    UnlockFolder,
    SortName,
    SortDate,
    SortSize,
    SortType,
    ReverseSort,
    GroupNone,
    GroupName,
    GroupDate,
    GroupType,
    GroupSize,
    ReverseGroups,
    ExpandGroups,
    CollapseGroups,
    GlobalSearch,
    SelectAll,
    ClearSelection,
    InvertSelection,
    Undo,
    CreateFolder,
    Rename,
    Properties,
    Settings,
    PreviewSelected,
    Copy,
    Cut,
    Paste,
    Delete,
    DeletePermanently,
    CopyPath,
    MoveTo,
    AddToShelf,
    CompressZip,
    OpenWith,
    OpenItemLocation,
    CreateShortcut,
    RestoreFromRecycleBin,
    EmptyRecycleBin,
    RepairRecycleBin,
    FileHash,
    FolderSize,
    DiskAnalysis,
    OpenTerminal,
    OpenTerminalAdmin,
    ExportListing,
    CleanupDrive,
    ManageTags,
    BulkThumbnails,
    MapNetworkDrive,
    DisconnectNetworkDrive,
    AddNetworkLocation,
    #[cfg(feature = "online-updates")]
    CheckUpdates,
}

pub(crate) struct CommandSpec {
    pub command: Command,
    pub label_key: &'static str,
    pub help_key: &'static str,
    pub icon: SettingsIcon,
    pub shortcut: Option<ShortcutAction>,
}

struct Category {
    key: &'static str,
    commands: &'static [CommandSpec],
}

/// Display order: categories first, then each category's declaration order.
const CATEGORIES: [Category; 8] = [
    tabs::CATEGORY,
    navigation::CATEGORY,
    views::CATEGORY,
    arrange::CATEGORY,
    search::CATEGORY,
    selection::CATEGORY,
    files::CATEGORY,
    tools::CATEGORY,
];

pub(crate) static COMMANDS: LazyLock<Vec<Command>> = LazyLock::new(|| {
    CATEGORIES
        .iter()
        .flat_map(|category| category.commands.iter().map(|spec| spec.command))
        .collect()
});

static SPECS: LazyLock<HashMap<Command, (&'static str, &'static CommandSpec)>> =
    LazyLock::new(|| {
        CATEGORIES
            .iter()
            .flat_map(|category| {
                category
                    .commands
                    .iter()
                    .map(move |spec| (spec.command, (category.key, spec)))
            })
            .collect()
    });

impl Command {
    fn entry(self) -> (&'static str, &'static CommandSpec) {
        *SPECS
            .get(&self)
            .unwrap_or_else(|| panic!("{self:?} is missing from the command catalog"))
    }

    pub fn binding(self, shortcuts: &ShortcutBindings) -> Option<ShortcutBinding> {
        self.shortcut().map(|action| shortcuts.get(action))
    }

    pub fn label_key(self) -> &'static str {
        self.entry().1.label_key
    }

    pub fn help_key(self) -> &'static str {
        self.entry().1.help_key
    }

    pub fn category_key(self) -> &'static str {
        self.entry().0
    }

    pub fn shortcut(self) -> Option<ShortcutAction> {
        self.entry().1.shortcut
    }

    pub fn icon(self) -> SettingsIcon {
        self.entry().1.icon
    }
}

#[cfg(test)]
mod tests;
