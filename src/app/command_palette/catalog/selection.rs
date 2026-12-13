use super::{Category, Command, CommandSpec, SettingsIcon, ShortcutAction};

pub(super) const CATEGORY: Category = Category {
    key: "command_palette.selection",
    commands: &[
        spec!(SelectAll, "select_all", SelectAll, SelectAll),
        spec!(ClearSelection, "clear_selection", SelectNone),
        spec!(
            InvertSelection,
            "invert_selection",
            InvertSelection,
            InvertSelection
        ),
    ],
};
