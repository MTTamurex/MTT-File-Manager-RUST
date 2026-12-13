use super::{Category, Command, CommandSpec, SettingsIcon};

pub(super) const CATEGORY: Category = Category {
    key: "command_palette.arrange",
    commands: &[
        spec!(SortName, "sort_name", Sort),
        spec!(SortDate, "sort_date", Sort),
        spec!(SortSize, "sort_size", Sort),
        spec!(SortType, "sort_type", Sort),
        spec!(ReverseSort, "reverse_sort", Sort),
        spec!(GroupNone, "group_none", Layers),
        spec!(GroupName, "group_name", Layers),
        spec!(GroupDate, "group_date", Layers),
        spec!(GroupType, "group_type", Layers),
        spec!(GroupSize, "group_size", Layers),
        spec!(ReverseGroups, "reverse_groups", Layers),
        spec!(ExpandGroups, "expand_groups", ChevronRight),
        spec!(CollapseGroups, "collapse_groups", ChevronLeft),
    ],
};
