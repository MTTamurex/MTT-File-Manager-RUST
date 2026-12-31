use super::ExplorerPreferences;
use crate::infrastructure::app_state_db::AppStateDb;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandBarLayout {
    Traditional,
    Integrated,
}

impl CommandBarLayout {
    const KEY: &'static str = "command_bar_layout";

    fn saved(prefs: &HashMap<String, String>) -> Option<Self> {
        match prefs.get(Self::KEY)?.as_str() {
            "traditional" => Some(Self::Traditional),
            "integrated" => Some(Self::Integrated),
            _ => None,
        }
    }

    pub(super) fn load(prefs: &HashMap<String, String>) -> Self {
        Self::saved(prefs).unwrap_or_else(|| {
            if prefs
                .get("tab_orientation")
                .is_some_and(|s| s == "vertical")
            {
                Self::Integrated
            } else {
                Self::Traditional
            }
        })
    }

    pub(crate) fn preference(self) -> (&'static str, String) {
        let value = match self {
            Self::Traditional => "traditional",
            Self::Integrated => "integrated",
        };
        (Self::KEY, value.into())
    }
}

impl ExplorerPreferences {
    pub(crate) fn shows_traditional_command_bar(&self) -> bool {
        self.command_bar_layout == CommandBarLayout::Traditional && !self.hide_command_bar
    }

    pub(in crate::app) fn load_at_startup(
        prefs: &HashMap<String, String>,
        db: &AppStateDb,
    ) -> Self {
        let mut result = Self::load(prefs);
        // Freeze the previous layout before the first change of tab orientation.
        // Another window may have made an explicit choice since the startup read.
        if CommandBarLayout::saved(prefs).is_none() {
            let write =
                db.set_preferences_batch_with_related(&[], CommandBarLayout::KEY, |latest| {
                    if let Some(layout) = CommandBarLayout::saved(latest) {
                        result.command_bar_layout = layout;
                        Vec::new()
                    } else {
                        vec![result.command_bar_layout.preference()]
                    }
                });
            if let Err(error) = write {
                log::warn!("[PREFERENCES] Could not save the initial command bar layout: {error}");
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::CommandBarLayout::{Integrated, Traditional};
    use super::*;
    use crate::app::init_preferences::StartupPreferences;
    use crate::app::operations::preferences::writer::PreferenceWriter;
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn only_the_first_start_uses_the_tab_orientation() {
        for (orientation, expected) in [(None, Traditional), (Some("vertical"), Integrated)] {
            for previous in [None, Some("invalid")] {
                let db = AppStateDb::new_in_memory().unwrap();
                if let Some(value) = orientation {
                    db.set_preference("tab_orientation", value).unwrap();
                }
                if let Some(value) = previous {
                    db.set_preference(CommandBarLayout::KEY, value).unwrap();
                }
                let first = StartupPreferences::load(&db);
                assert_eq!(first.explorer_preferences.command_bar_layout, expected);
                let mut tabs = first.tab_preferences.layout;
                tabs.vertical = !tabs.vertical;
                db.set_preferences_batch(&tabs.preferences()).unwrap();
                let next = StartupPreferences::load(&db);
                assert_eq!(next.tab_preferences.layout, tabs);
                assert_eq!(next.explorer_preferences.command_bar_layout, expected);
            }
        }
    }

    #[test]
    fn visibility_tab_orientation_and_older_windows_leave_the_layout_alone() {
        let db = Arc::new(AppStateDb::new_in_memory().unwrap());
        let mut writer = PreferenceWriter::new(db.clone()).unwrap();
        let stale = db.get_all_preferences();
        for layout in [Integrated, Traditional] {
            let old = StartupPreferences::load(&db);
            let mut visibility = old.explorer_preferences;
            visibility.hide_command_bar = !visibility.hide_command_bar;
            let guard = db.test_hold_writer();
            writer.submit(vec![layout.preference()]).unwrap();
            writer
                .submit(vec![visibility.command_bar_preference()])
                .unwrap();
            let last = writer
                .submit(old.tab_preferences.layout.preferences())
                .unwrap();
            drop(guard);
            assert!(writer.wait(last, Duration::from_secs(2)));
            db.set_preferences_batch(
                &old.explorer_preferences
                    .preferences(false)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            let loaded = StartupPreferences::load(&db);
            assert_eq!(loaded.explorer_preferences.command_bar_layout, layout);
            assert_eq!(
                loaded.explorer_preferences.hide_command_bar,
                visibility.hide_command_bar
            );
            // A concurrent startup may still have a snapshot from before migration.
            assert_eq!(
                ExplorerPreferences::load_at_startup(&stale, &db).command_bar_layout,
                layout
            );
            assert_eq!(
                db.get_preference(CommandBarLayout::KEY),
                Some(layout.preference().1)
            );
        }
    }

    #[test]
    fn retrying_a_layout_choice_keeps_other_windows_visibility_and_tab_changes() {
        let db = Arc::new(AppStateDb::new_in_memory().unwrap());
        let mut writer = PreferenceWriter::new(db.clone()).unwrap();
        let initial = StartupPreferences::load(&db);
        db.test_hold_writer()
            .execute_batch("PRAGMA query_only = ON")
            .unwrap();
        let failed = writer.submit(vec![Integrated.preference()]).unwrap();
        assert!(!writer.wait(failed, Duration::from_secs(2)));
        assert!(writer.take_failure());

        db.test_hold_writer()
            .execute_batch("PRAGMA query_only = OFF")
            .unwrap();
        let mut tabs = initial.tab_preferences.layout;
        tabs.vertical = true;
        let mut other = initial.explorer_preferences;
        other.hide_command_bar = true;
        let mut changes = tabs.preferences();
        changes.push(other.command_bar_preference());
        db.set_preferences_batch(&changes).unwrap();
        let retry = writer.retry_failed().unwrap();
        assert!(writer.wait(retry, Duration::from_secs(2)));
        let restored = StartupPreferences::load(&db);
        assert_eq!(restored.explorer_preferences.command_bar_layout, Integrated);
        assert!(restored.explorer_preferences.hide_command_bar);
        assert_eq!(restored.tab_preferences.layout, tabs);
    }
}
