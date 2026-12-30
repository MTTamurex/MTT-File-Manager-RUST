use crate::application::context_menu::ContextMenuItem;
use crate::domain::file_entry::GroupMode;
use rust_i18n::t;

pub(super) fn menu(
    choices: Vec<(GroupMode, String)>,
    current: GroupMode,
    descending: bool,
    enabled: bool,
) -> ContextMenuItem {
    let mut sub_items = Vec::new();
    for (index, (mode, label)) in choices.into_iter().enumerate() {
        // Dynamic columns must not overlap the direction commands or the Sort by submenu.
        let base = if matches!(mode, GroupMode::Column(_)) {
            -20_000
        } else {
            -300
        };
        sub_items.push(
            ContextMenuItem::new(base - index as i32, label)
                .with_command(format!("group:{}", mode.preference_value()))
                .checked(current == mode)
                .enabled(enabled),
        );
    }
    sub_items.push(ContextMenuItem::separator());
    for (id, value, label) in [
        (-306, false, t!("grouping.ascending")),
        (-307, true, t!("grouping.descending")),
    ] {
        sub_items.push(
            ContextMenuItem::new(id, label)
                .with_command(if value {
                    "group_direction:descending"
                } else {
                    "group_direction:ascending"
                })
                .checked(current != GroupMode::None && descending == value)
                .enabled(enabled && current != GroupMode::None),
        );
    }
    ContextMenuItem::new(-299, t!("secondary_toolbar.group_by"))
        .with_svg_icon("group")
        .with_subitems(sub_items)
        .enabled(enabled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::column_state::choices::{group_options, quick_sort};
    use crate::domain::file_entry::SortMode;
    use crate::domain::list_columns::{ColumnId, ColumnPreferences, ColumnScope, PropertyId};
    use crate::infrastructure::windows::column_properties::PropertyColumn;

    fn choices() -> Vec<(GroupMode, String)> {
        group_options(ColumnScope::Files, &ColumnPreferences::default(), &[])
    }

    #[test]
    fn grouping_choices_and_direction_follow_availability() {
        for enabled in [false, true] {
            let menu = menu(choices(), GroupMode::Type, true, enabled);
            assert_eq!(menu.is_enabled, enabled);
            assert!(menu
                .sub_items
                .iter()
                .filter(|item| !item.is_separator)
                .all(|item| item.is_enabled == enabled));
            let checked: Vec<_> = menu
                .sub_items
                .iter()
                .filter(|item| item.is_checked)
                .map(|item| item.command_string.as_deref().unwrap())
                .collect();
            assert_eq!(checked, ["group:type", "group_direction:descending"]);
        }
    }

    #[test]
    fn ungrouped_view_allows_grouping_but_not_direction_changes() {
        let menu = menu(choices(), GroupMode::None, false, true);
        for item in menu.sub_items.iter().filter(|item| !item.is_separator) {
            let command = item.command_string.as_deref().unwrap();
            assert_eq!(item.is_enabled, command.starts_with("group:"));
            assert_eq!(item.is_checked, command == "group:none");
        }
    }

    #[test]
    fn custom_groups_preserve_the_property_command_and_do_not_shadow_direction_items() {
        let id = ColumnId::Property(PropertyId {
            fmtid: u128::MAX,
            pid: 7,
        });
        let catalog = [PropertyColumn {
            id,
            canonical_name: "System.Media.Duration".into(),
            label: "Length".into(),
        }];
        let buttons = [SortMode::Column(ColumnId::Tags), SortMode::Column(id)];
        let mut columns = ColumnPreferences::default();
        quick_sort::sync_details(&mut columns, &catalog, &buttons);
        for enabled in [true, false] {
            let options = group_options(ColumnScope::Files, &columns, &catalog);
            let menu = menu(options, GroupMode::Column(id), false, enabled);
            let mut ids = std::collections::HashSet::new();
            for item in menu.sub_items.iter().filter(|item| !item.is_separator) {
                assert!(item.id < 0 && ids.insert(item.id));
                assert_eq!(item.is_enabled, enabled);
            }
            let item = menu
                .sub_items
                .iter()
                .find(|item| item.text == "Length")
                .unwrap();
            assert!(item.is_checked);
            let value = item
                .command_string
                .as_deref()
                .unwrap()
                .strip_prefix("group:")
                .unwrap();
            assert_eq!(GroupMode::from_preference(value), GroupMode::Column(id));
        }
    }
}
