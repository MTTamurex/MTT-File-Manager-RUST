//! Ordered, window-wide command bar preferences. The active pane owns the sort itself.
use super::column_state::choices::FILE_SORT_MODES;
use crate::domain::file_entry::{SortMode, ViewMode};
use std::collections::{HashMap, HashSet};

const ENABLED: &str = "quick_sort_enabled";
const BUTTONS: &str = "quick_sort_buttons";

#[derive(Debug, PartialEq)]
pub(crate) struct QuickSortPreferences {
    pub enabled: bool,
    pub buttons: Vec<SortMode>,
}

impl QuickSortPreferences {
    pub fn load(prefs: &HashMap<String, String>) -> Self {
        let mut seen = HashSet::new();
        let buttons = prefs
            .get(BUTTONS)
            .and_then(|value| serde_json::from_str::<Vec<String>>(value).ok())
            .map(|values| {
                values
                    .iter()
                    .filter_map(|value| SortMode::try_from_preference(value))
                    .filter(|mode| seen.insert(*mode))
                    .collect()
            })
            // An explicitly empty list keeps the dropdown, including after a restart.
            .unwrap_or_else(|| FILE_SORT_MODES.to_vec());
        Self {
            enabled: prefs.get(ENABLED).is_some_and(|value| value == "true"),
            buttons,
        }
    }

    pub fn preferences(&self) -> [(&'static str, String); 2] {
        let buttons: Vec<_> = self
            .buttons
            .iter()
            .copied()
            .map(SortMode::preference_value)
            .collect();
        [
            (ENABLED, self.enabled.to_string()),
            (
                BUTTONS,
                serde_json::to_string(&buttons).expect("sort identities serialize"),
            ),
        ]
    }

    pub fn buttons_for(&self, view: ViewMode, locked: bool) -> &[SortMode] {
        if self.enabled && view != ViewMode::List && !locked {
            &self.buttons
        } else {
            &[]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::init_preferences::StartupPreferences;
    use crate::app::operations::preferences::writer::PreferenceWriter;
    use crate::domain::list_columns::{ColumnId, PropertyId};
    use crate::infrastructure::app_state_db::AppStateDb;
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn defaults_are_optional_and_follow_the_active_view() {
        let mut prefs = QuickSortPreferences::load(&HashMap::new());
        assert!(!prefs.enabled);
        assert_eq!(
            prefs.buttons,
            [
                SortMode::Name,
                SortMode::Date,
                SortMode::Size,
                SortMode::Type
            ]
        );
        assert!(prefs.buttons_for(ViewMode::Grid, false).is_empty());
        prefs.enabled = true;
        for mode in [ViewMode::Grid, ViewMode::ColumnList, ViewMode::Miller] {
            assert_eq!(prefs.buttons_for(mode, false), FILE_SORT_MODES);
            assert!(prefs.buttons_for(mode, true).is_empty());
            assert_eq!(prefs.buttons_for(mode, false), FILE_SORT_MODES);
        }
        assert!(prefs.buttons_for(ViewMode::List, false).is_empty());
    }

    #[test]
    fn unknown_and_duplicate_entries_do_not_reinsert_removed_buttons() {
        let prefs = HashMap::from([(
            BUTTONS.into(),
            r#"["type","unknown","date","type","column:bad"]"#.into(),
        )]);
        assert_eq!(
            QuickSortPreferences::load(&prefs).buttons,
            [SortMode::Type, SortMode::Date]
        );
    }

    #[test]
    fn custom_order_and_an_explicitly_empty_list_survive_restart() {
        let db = Arc::new(AppStateDb::new_in_memory().unwrap());
        let mut writer = PreferenceWriter::new(db.clone()).unwrap();
        let mut prefs = StartupPreferences::load(&db).quick_sort;
        let property = SortMode::Column(ColumnId::Property(PropertyId {
            fmtid: u128::MAX,
            pid: 7,
        }));
        for buttons in [
            vec![property, SortMode::DriveLetter, SortMode::Size],
            vec![],
        ] {
            prefs.buttons = buttons;
            for enabled in [true, false] {
                prefs.enabled = enabled;
                let id = writer.submit(prefs.preferences().into()).unwrap();
                assert!(writer.wait(id, Duration::from_secs(2)));
                assert_eq!(StartupPreferences::load(&db).quick_sort, prefs);
            }
        }
    }
}
