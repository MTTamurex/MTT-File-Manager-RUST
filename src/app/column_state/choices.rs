//! Criteria shared by the command bar, its settings and the context menu.
use crate::app::ImageViewerApp;
use crate::domain::file_entry::{GroupMode, SortMode};
use crate::domain::list_columns::{
    ColumnId, ColumnLayout, ColumnPreferences, ColumnScope, ColumnSetting,
};
use crate::infrastructure::windows::column_properties::PropertyColumn;
use rust_i18n::t;

pub(crate) mod quick_sort;
mod selection;

pub(crate) const FILE_SORT_MODES: [SortMode; 4] = [
    SortMode::Name,
    SortMode::Date,
    SortMode::Size,
    SortMode::Type,
];
const DRIVE_SORT_MODES: [SortMode; 4] = [
    SortMode::Name,
    SortMode::DriveTotalSpace,
    SortMode::DriveFreeSpace,
    SortMode::DriveLetter,
];

pub(crate) fn sort_label(mode: SortMode, catalog: &[PropertyColumn]) -> String {
    match mode {
        SortMode::Name => t!("secondary_toolbar.sort_name"),
        SortMode::Date => t!("secondary_toolbar.sort_date"),
        SortMode::Size => t!("secondary_toolbar.sort_size"),
        SortMode::Type => t!("secondary_toolbar.sort_type"),
        SortMode::DriveTotalSpace => t!("secondary_toolbar.sort_total_space"),
        SortMode::DriveFreeSpace => t!("secondary_toolbar.sort_free_space"),
        SortMode::DriveLetter => t!("secondary_toolbar.sort_drive_letter"),
        SortMode::Column(id) => return label(id, catalog),
    }
    .into_owned()
}

pub(crate) fn group_label(mode: GroupMode, catalog: &[PropertyColumn]) -> String {
    match mode {
        GroupMode::None => t!("secondary_toolbar.group_none"),
        GroupMode::Name => t!("secondary_toolbar.group_name"),
        GroupMode::Date => t!("secondary_toolbar.group_date"),
        GroupMode::Type => t!("secondary_toolbar.group_type"),
        GroupMode::Size => t!("secondary_toolbar.group_size"),
        GroupMode::Column(id) => return label(id, catalog),
    }
    .into_owned()
}

fn label(id: ColumnId, catalog: &[PropertyColumn]) -> String {
    match id {
        ColumnId::Media(field) => field.label(),
        ColumnId::Tags => rust_i18n::t!("column_headers.app_tags").to_string(),
        ColumnId::OriginalLocation => rust_i18n::t!("column_headers.original_location").to_string(),
        ColumnId::Location => rust_i18n::t!("column_headers.location").to_string(),
        _ => catalog
            .iter()
            .find(|column| column.id == id)
            .map(|column| column.label.clone())
            .unwrap_or_else(|| rust_i18n::t!("column_headers.custom_sort").to_string()),
    }
}

fn is_extra(id: ColumnId) -> bool {
    matches!(
        id,
        ColumnId::Media(_)
            | ColumnId::Property(_)
            | ColumnId::Tags
            | ColumnId::OriginalLocation
            | ColumnId::Location
    )
}

pub(crate) fn additional_columns(layout: &ColumnLayout) -> impl Iterator<Item = &ColumnSetting> {
    layout
        .columns
        .iter()
        .filter(|column| column.is_visible() && is_extra(column.id))
}

fn additional_ids(layout: &ColumnLayout) -> impl Iterator<Item = ColumnId> + '_ {
    let mut columns: Vec<_> = additional_columns(layout).collect();
    // Keep manually selected columns in header order, then follow the saved
    // buttons, without moving resized or rearranged headers in Details.
    columns.sort_by_key(|column| {
        if column.visible {
            None
        } else {
            column.quick_sort_position
        }
    });
    columns.into_iter().map(|column| column.id)
}

pub(crate) fn scope(app: &ImageViewerApp) -> ColumnScope {
    ColumnScope::from_view(
        app.navigation_state.is_computer_view,
        app.navigation_state.is_recycle_bin_view,
        crate::domain::special_paths::is_search_view_path(&app.navigation_state.current_path),
    )
}

pub(crate) fn group_choices(app: &ImageViewerApp) -> Vec<(GroupMode, String)> {
    group_options(scope(app), &app.columns.preferences, &app.columns.catalog)
}

pub(crate) fn group_options(
    scope: ColumnScope,
    preferences: &ColumnPreferences,
    catalog: &[PropertyColumn],
) -> Vec<(GroupMode, String)> {
    let mut options: Vec<_> = [
        GroupMode::None,
        GroupMode::Name,
        GroupMode::Date,
        GroupMode::Type,
        GroupMode::Size,
    ]
    .into_iter()
    .map(|mode| (mode, group_label(mode, catalog)))
    .collect();
    if scope != ColumnScope::Computer {
        let columns = additional_ids(preferences.layout(scope));
        options.extend(columns.map(|id| (GroupMode::Column(id), label(id, catalog))));
    }
    options
}

fn base_modes(scope: ColumnScope) -> impl Iterator<Item = SortMode> {
    let defaults = if scope == ColumnScope::Computer {
        DRIVE_SORT_MODES
    } else {
        FILE_SORT_MODES
    };
    defaults.into_iter()
}

fn sort_modes(
    preferences: &ColumnPreferences,
    scope: ColumnScope,
) -> impl Iterator<Item = SortMode> + '_ {
    base_modes(scope).chain(additional_ids(preferences.layout(scope)).map(SortMode::Column))
}

pub(crate) fn sort_choices(app: &ImageViewerApp) -> Vec<(SortMode, String)> {
    sort_options(scope(app), &app.columns.preferences, &app.columns.catalog)
}

pub(crate) fn sort_options(
    scope: ColumnScope,
    preferences: &ColumnPreferences,
    catalog: &[PropertyColumn],
) -> Vec<(SortMode, String)> {
    sort_modes(preferences, scope)
        .map(|mode| (mode, sort_label(mode, catalog)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::list_columns::PropertyId;

    #[test]
    fn drive_and_file_sort_choices_match_their_scope() {
        let mut prefs = ColumnPreferences::default();
        prefs.files.set_visible(ColumnId::Tags, true);
        assert_eq!(
            sort_modes(&prefs, ColumnScope::Computer).collect::<Vec<_>>(),
            [
                SortMode::Name,
                SortMode::DriveTotalSpace,
                SortMode::DriveFreeSpace,
                SortMode::DriveLetter
            ]
        );
        assert_eq!(
            sort_modes(&prefs, ColumnScope::Files).collect::<Vec<_>>(),
            [
                SortMode::Name,
                SortMode::Date,
                SortMode::Size,
                SortMode::Type,
                SortMode::Column(ColumnId::Tags)
            ]
        );
    }

    #[test]
    fn grouping_keeps_the_standard_choices_and_the_order_of_visible_columns() {
        let property = ColumnId::Property(PropertyId { fmtid: 1, pid: 3 });
        let catalog = vec![PropertyColumn {
            id: property,
            canonical_name: "System.Media.Duration".into(),
            label: "Length".into(),
        }];
        let mut prefs = ColumnPreferences::default();
        prefs.files.set_visible(property, true);
        prefs.files.set_visible(ColumnId::Tags, true);
        prefs.files.move_before(ColumnId::Tags, Some(property));
        let buttons = [
            SortMode::Column(property),
            SortMode::Name,
            SortMode::Column(ColumnId::Tags),
        ];
        quick_sort::sync_details(&mut prefs, &catalog, &buttons);
        let choices = group_options(ColumnScope::Files, &prefs, &catalog);
        assert_eq!(
            choices.iter().map(|(mode, _)| *mode).collect::<Vec<_>>(),
            [
                GroupMode::None,
                GroupMode::Name,
                GroupMode::Date,
                GroupMode::Type,
                GroupMode::Size,
                GroupMode::Column(ColumnId::Tags),
                GroupMode::Column(property),
            ]
        );
        assert_eq!(choices.last().unwrap().1, "Length");
    }

    #[test]
    fn grouping_keeps_a_hidden_column_until_its_shortcut_is_removed() {
        let id = ColumnId::Property(PropertyId { fmtid: 1, pid: 3 });
        let catalog = vec![PropertyColumn {
            id,
            canonical_name: "System.Media.Duration".into(),
            label: "Length".into(),
        }];
        let mut prefs = ColumnPreferences::default();
        let offered = |prefs: &ColumnPreferences| {
            group_options(ColumnScope::Files, prefs, &catalog)
                .contains(&(GroupMode::Column(id), "Length".into()))
        };
        prefs.files.set_visible(id, true);
        assert!(offered(&prefs));
        prefs.files.set_visible(id, false);
        quick_sort::sync_details(&mut prefs, &catalog, &[SortMode::Column(id)]);
        assert!(offered(&prefs));
        quick_sort::sync_details(&mut prefs, &catalog, &[]);
        assert!(!offered(&prefs));
        assert_eq!(group_label(GroupMode::Column(id), &catalog), "Length");
    }

    #[test]
    fn selectors_only_use_the_layout_of_the_current_view_scope() {
        let id = ColumnId::Property(PropertyId { fmtid: 1, pid: 3 });
        let mut preferences = crate::domain::list_columns::ColumnPreferences::default();
        preferences.files.set_visible(id, true);
        preferences
            .recycle_bin
            .set_visible(ColumnId::OriginalLocation, true);
        assert_eq!(
            additional_ids(preferences.layout(ColumnScope::Files)).collect::<Vec<_>>(),
            [id]
        );
        assert!(additional_ids(preferences.layout(ColumnScope::Computer))
            .next()
            .is_none());
        assert_eq!(
            additional_ids(preferences.layout(ColumnScope::RecycleBin)).collect::<Vec<_>>(),
            [ColumnId::OriginalLocation]
        );
    }
}
