use super::{Category, Command, CommandSpec, SettingsIcon, ShortcutAction};

pub(super) const CATEGORY: Category = Category {
    key: "command_palette.tabs",
    commands: &[
        spec!(NewTab, "new_tab", Tabs, NewTab),
        spec!(CloseTab, "close_tab", Close, CloseTab),
        spec!(ReopenTab, "reopen_tab", Clock, ReopenClosedTab),
        spec!(NextTab, "next_tab", ChevronRight, NextTab),
        spec!(PreviousTab, "previous_tab", ChevronLeft, PreviousTab),
        spec!(MoveTabLeft, "move_tab_left", Back, MoveTabLeft),
        spec!(MoveTabRight, "move_tab_right", Forward, MoveTabRight),
        spec!(DuplicateTab, "duplicate_tab", Copy),
        spec!(CloseTabsLeft, "close_tabs_left", Close),
        spec!(CloseTabsRight, "close_tabs_right", Close),
        spec!(TogglePinTab, "toggle_pin_tab", Pin),
        spec!(SaveTabGroup, "save_tab_group", Layers),
        spec!(DetachTab, "detach_tab", ExternalLink),
    ],
};
