use super::{Category, Command, CommandSpec, SettingsIcon, ShortcutAction};

pub(super) const CATEGORY: Category = Category {
    key: "command_palette.search",
    commands: &[spec!(
        GlobalSearch,
        "global_search",
        SearchComputer,
        GlobalSearch
    )],
};
