use super::*;
use crate::app::column_state::choices::{group_options, sort_options, FILE_SORT_MODES};
use crate::app::quick_sort::QuickSortPreferences;
use crate::domain::file_entry::{GroupMode, ViewMode};
use crate::domain::list_columns::PropertyId;
use ColumnScope::{Computer, Files, RecycleBin, SearchResults};
use SortMode::{Column, DriveFreeSpace, DriveLetter, DriveTotalSpace, Name};

fn property(pid: u32, canonical: &str, label: &str) -> PropertyColumn {
    PropertyColumn {
        id: ColumnId::Property(PropertyId { fmtid: 1, pid }),
        canonical_name: canonical.to_owned(),
        label: label.to_owned(),
    }
}

fn enabled(buttons: &[SortMode]) -> QuickSortPreferences {
    QuickSortPreferences {
        enabled: true,
        buttons: buttons.to_vec(),
    }
}

#[test]
fn media_remains_in_the_picker_but_menus_require_a_column_or_button() {
    for scope in [Files, SearchResults, RecycleBin, Computer] {
        for field in [
            MediaColumn::Resolution,
            MediaColumn::Width,
            MediaColumn::Height,
        ] {
            let id = ColumnId::Media(field);
            let mode = Column(id);
            let available = scope != Computer;
            assert_eq!(
                candidates(scope, &[], &FILE_SORT_MODES, &field.label())
                    .iter()
                    .any(|c| c.mode == mode),
                available
            );
            let mut prefs = ColumnPreferences::default();
            for (manual, linked) in [
                (false, false),
                (false, true),
                (false, false),
                (true, true),
                (true, false),
            ] {
                prefs.layout_mut(scope).set_visible(id, available && manual);
                let buttons = if linked { vec![Name, mode] } else { vec![Name] };
                sync_details(&mut prefs, &[], &buttons);
                let offered = available && (manual || linked);
                assert_eq!(prefs.layout(scope).is_visible(id), offered);
                let bar = button_choices(scope, &prefs, &[], &buttons);
                assert_eq!(
                    bar.iter().filter(|(m, _)| *m == mode).count(),
                    usize::from(offered)
                );
                assert_eq!(
                    sort_options(scope, &prefs, &[])
                        .iter()
                        .filter(|(m, _)| *m == mode)
                        .count(),
                    usize::from(offered)
                );
                let groups = group_options(scope, &prefs, &[]);
                assert_eq!(
                    groups
                        .iter()
                        .filter(|(m, _)| *m == GroupMode::Column(id))
                        .count(),
                    usize::from(offered)
                );
            }
            assert_eq!(SortMode::from_preference(&mode.preference_value()), mode);
            let group = GroupMode::Column(id);
            assert_eq!(GroupMode::from_preference(&group.preference_value()), group);
        }
    }
}

#[test]
fn disabling_buttons_keeps_added_criteria_in_the_dropdown() {
    let catalog = [property(1, "System.Media.Duration", "Length")];
    let mut columns = ColumnPreferences::default();
    columns.files.set_visible(ColumnId::Tags, true);
    let mut quick_sort = enabled(&FILE_SORT_MODES);
    let added = candidates(Files, &catalog, &quick_sort.buttons, "duration")[0].mode;
    quick_sort
        .buttons
        .extend([added, Column(ColumnId::Tags), DriveLetter]);
    assert!(!columns.files.is_visible(catalog[0].id));
    sync_details(&mut columns, &catalog, &quick_sort.buttons);

    for (enabled, view) in [(false, ViewMode::Grid), (true, ViewMode::List)] {
        quick_sort.enabled = enabled;
        assert!(quick_sort.buttons_for(view, false).is_empty());
        assert!(columns.files.is_visible(catalog[0].id));
        let menu = sort_options(Files, &columns, &catalog);
        let base = base_modes(Files).count();
        assert_eq!(menu.len(), base + 2);
        assert_eq!(menu[base].0, Column(ColumnId::Tags));
        assert_eq!(menu[base + 1], (added, "Length".into()));
        let groups = group_options(Files, &columns, &catalog);
        assert_eq!(
            groups.last().unwrap(),
            &(GroupMode::Column(catalog[0].id), "Length".into())
        );
        let drives = sort_options(Computer, &columns, &catalog);
        assert!(!drives.iter().any(|(mode, _)| *mode == added));
    }
}

#[test]
fn grouping_filters_saved_properties_by_location_in_saved_order() {
    let catalog = [
        property(1, "System.Media.Duration", "Length"),
        property(2, "System.Rating", "Rating"),
        property(3, "System.Volume.FileSystem", "File system"),
        property(4, "System.DateCreated", "Creation time"),
    ];
    let mut prefs = ColumnPreferences::default();
    prefs.search_results.set_visible(ColumnId::Location, false);
    let buttons = [
        DriveLetter,
        Column(catalog[1].id),
        Column(ColumnId::Tags),
        Column(catalog[0].id),
        Column(catalog[2].id),
        Column(ColumnId::Location),
        Column(ColumnId::OriginalLocation),
    ];
    sync_details(&mut prefs, &catalog, &buttons);
    for scope in [Files, SearchResults, RecycleBin, Computer] {
        let columns: Vec<_> = group_options(scope, &prefs, &catalog)
            .into_iter()
            .filter_map(|(mode, _)| match mode {
                GroupMode::Column(id) => Some(id),
                _ => None,
            })
            .collect();
        let mut expected = vec![catalog[1].id, ColumnId::Tags, catalog[0].id];
        match scope {
            Files => {}
            SearchResults => expected.push(ColumnId::Location),
            RecycleBin => expected.push(ColumnId::OriginalLocation),
            Computer => expected.clear(),
        }
        assert_eq!(columns, expected, "{scope:?}");
    }
}

#[test]
fn registered_file_properties_can_be_added_to_the_default_bar() {
    use crate::infrastructure::windows::{column_properties, metadata::utils::ComGuard};
    let _com = ComGuard::new().unwrap();
    let catalog = column_properties::catalog().unwrap();
    let options = candidates(Files, &catalog, &FILE_SORT_MODES, "");
    let created = Column(ColumnId::Property(column_properties::DATE_CREATED));
    assert!(options.iter().any(|choice| choice.mode == created));
    assert!(options
        .iter()
        .all(|choice| available(choice.mode, Files, &catalog)));
    let (checked, unchecked) = options.split_at(FILE_SORT_MODES.len());
    assert!(checked.iter().map(|choice| choice.mode).eq(FILE_SORT_MODES));
    assert!(unchecked.iter().all(|choice| matches!(
        choice.mode,
        Column(ColumnId::Tags | ColumnId::Property(_) | ColumnId::Media(_))
    )));
    let bar = button_choices(Files, &ColumnPreferences::default(), &catalog, &[created]);
    assert!(bar.iter().any(|(mode, _)| *mode == created));
    for column in catalog.iter().filter(|column| {
        matches!(
            column.canonical_name.as_str(),
            "System.DateCreated"
                | "System.Media.Duration"
                | "System.Rating"
                | "System.Photo.DateTaken"
        )
    }) {
        let matches = candidates(Files, &catalog, &FILE_SORT_MODES, &column.canonical_name);
        assert!(matches
            .iter()
            .any(|choice| choice.mode == Column(column.id)));
    }
}

#[test]
fn the_catalog_offers_hidden_properties_and_only_selection_links_them_to_details() {
    let duration = property(1, "System.Media.Duration", "Length");
    let created = property(2, "System.DateCreated", "Creation time");
    let catalog = [duration.clone(), created.clone(), duration.clone()];
    let mut prefs = ColumnPreferences::default();
    let modes = |query| {
        candidates(Files, &catalog, &FILE_SORT_MODES, query)
            .into_iter()
            .map(|choice| choice.mode)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        modes(""),
        [
            Name,
            SortMode::Date,
            SortMode::Size,
            SortMode::Type,
            Column(ColumnId::Media(MediaColumn::Resolution)),
            Column(ColumnId::Media(MediaColumn::Width)),
            Column(ColumnId::Media(MediaColumn::Height)),
            Column(ColumnId::Tags),
            Column(duration.id),
            Column(created.id)
        ]
    );
    assert_eq!(modes("  LENGth "), [Column(duration.id)]);
    assert_eq!(modes("duration"), [Column(duration.id)]);
    assert_eq!(modes("DateCreated"), [Column(created.id)]);
    assert!(modes("absent").is_empty());

    let favorites = [Column(duration.id), Name, Column(ColumnId::Tags)];
    assert!(!prefs.files.is_visible(duration.id));
    sync_details(&mut prefs, &catalog, &favorites);
    let options = sort_options(Files, &prefs, &catalog);
    assert_eq!(options.len(), base_modes(Files).count() + 2);
    assert!(options.contains(&(Column(duration.id), "Length".into())));
    assert!(!options.iter().any(|(mode, _)| *mode == Column(created.id)));
    for query in ["Length", "duration"] {
        let found = candidates(Files, &catalog, &favorites, query);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].mode, Column(duration.id));
    }
    let all = candidates(Files, &catalog, &favorites, "");
    assert!(all
        .iter()
        .take(favorites.len())
        .map(|c| c.mode)
        .eq(favorites));
    assert_eq!(all[favorites.len()].mode, SortMode::Date);
    assert!(prefs.files.is_visible(duration.id));
    assert!(prefs.files.is_visible(ColumnId::Tags));
    assert!(!prefs.files.is_visible(created.id));
}

#[test]
fn settings_and_toolbar_filter_the_same_shared_favorites_by_location() {
    let catalog = [
        property(1, "System.Media.Duration", "Length"),
        property(2, "System.Volume.FileSystem", "File system"),
        property(3, "System.Recycle.DateDeleted", "Deleted"),
        property(4, "System.DateModified", "Modified"),
    ];
    let length = Column(catalog[0].id);
    let volume = Column(catalog[1].id);
    let folder = Column(ColumnId::Location);
    let original = Column(ColumnId::OriginalLocation);
    let favorites = [
        Name,
        DriveLetter,
        DriveFreeSpace,
        DriveTotalSpace,
        length,
        volume,
        folder,
        original,
    ];
    let mut columns = ColumnPreferences::default();
    sync_details(&mut columns, &catalog, &favorites);
    for scope in [Files, Computer, RecycleBin, SearchResults] {
        let offered = candidates(scope, &catalog, &favorites, "");
        let bar = button_choices(scope, &columns, &catalog, &favorites);
        assert!(offered
            .iter()
            .take(bar.len())
            .map(|c| c.mode)
            .eq(bar.iter().map(|(mode, _)| *mode)));
        for (mode, expected) in [
            (DriveLetter, scope == Computer),
            (DriveFreeSpace, scope == Computer),
            (DriveTotalSpace, scope == Computer),
            (length, scope != Computer),
            (volume, scope == Computer),
            (folder, scope == SearchResults),
            (original, scope == RecycleBin),
        ] {
            if let Column(id) = mode {
                assert_eq!(
                    columns.layout(scope).is_visible(id),
                    expected,
                    "{scope:?}: {mode:?}"
                );
            }
            assert_eq!(
                offered.iter().any(|c| c.mode == mode),
                expected,
                "{scope:?}: {mode:?}"
            );
            assert_eq!(
                bar.iter().any(|(id, _)| *id == mode),
                expected,
                "{scope:?}: {mode:?}"
            );
        }
        assert!(!offered.iter().any(|c| c.mode == Column(catalog[2].id)));
        assert_eq!(
            offered.iter().any(|c| c.mode == Column(catalog[3].id)),
            scope == RecycleBin
        );
    }
}

#[test]
fn a_windows_column_has_one_button_while_visible_or_configured() {
    let catalog = [property(1, "System.Rating", "Rating")];
    let id = catalog[0].id;
    let mut prefs = ColumnPreferences::default();
    for visible in [true, false] {
        prefs.files.set_visible(id, visible);
        for buttons in [&[Column(id), Name][..], &[Name][..]] {
            sync_details(&mut prefs, &catalog, buttons);
            let choices = button_choices(Files, &prefs, &catalog, buttons);
            assert_eq!(
                choices
                    .iter()
                    .filter(|(mode, _)| *mode == Column(id))
                    .count(),
                usize::from(visible || buttons.contains(&Column(id)))
            );
            assert_eq!(
                sort_options(Files, &prefs, &catalog)
                    .iter()
                    .any(|(mode, _)| *mode == Column(id)),
                visible || buttons.contains(&Column(id))
            );
        }
    }
}

#[test]
fn switching_views_keeps_details_criteria_available_without_editing_saved_buttons() {
    let resolution = ColumnId::Media(MediaColumn::Resolution);
    let width = ColumnId::Media(MediaColumn::Width);
    let mut prefs = ColumnPreferences::default();
    prefs.files.set_visible(resolution, true);
    prefs.files.set_visible(width, true);
    prefs.files.set_visible(ColumnId::Tags, true);
    prefs.files.move_before(width, Some(resolution));
    let quick = enabled(&[Column(ColumnId::Tags), SortMode::Size, Name]);
    sync_details(&mut prefs, &[], &quick.buttons);
    let choices =
        |view, locked| button_choices(Files, &prefs, &[], quick.buttons_for(view, locked));
    assert!(choices(ViewMode::List, false).is_empty());
    assert!(sort_options(Files, &prefs, &[])
        .iter()
        .any(|(m, _)| *m == Column(resolution)));
    assert!(group_options(Files, &prefs, &[])
        .iter()
        .any(|(m, _)| *m == GroupMode::Column(resolution)));
    for view in [ViewMode::Grid, ViewMode::ColumnList, ViewMode::Miller] {
        let modes: Vec<_> = choices(view, false).into_iter().map(|(m, _)| m).collect();
        assert_eq!(
            modes,
            [
                Column(ColumnId::Tags),
                SortMode::Size,
                Name,
                Column(width),
                Column(resolution)
            ]
        );
        assert!(choices(view, true).is_empty());
    }
    assert!(button_choices(Files, &prefs, &[], &[]).is_empty());
    assert!(button_choices(Files, &prefs, &[], &[DriveLetter]).is_empty());
    assert_eq!(
        button_choices(Computer, &prefs, &[], &quick.buttons),
        vec![(Name, sort_label(Name, &[]))]
    );
    assert!(!button_choices(SearchResults, &prefs, &[], &quick.buttons)
        .iter()
        .any(|(m, _)| *m == Column(resolution)));
    assert!(!quick.buttons.contains(&Column(resolution)));
}
