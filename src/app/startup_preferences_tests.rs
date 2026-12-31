use super::init_preferences::StartupPreferences;
use super::operations::preferences::writer::PreferenceWriter;
use super::sidebar_mode::SidebarMode;
use super::startup_location::StartupLocation;
use crate::domain::date_format::DateFormat;
use crate::infrastructure::app_state_db::AppStateDb;
use std::sync::Arc;
use std::time::Duration;

#[test]
fn command_bar_remapping_survives_an_older_window_saving_other_shortcuts() {
    use super::shortcuts::{ShortcutAction, ShortcutBinding};
    use eframe::egui::Key;

    let db = Arc::new(AppStateDb::new_in_memory().unwrap());
    let mut writer = PreferenceWriter::new(db.clone()).unwrap();
    let original = StartupPreferences::load(&db);
    let bar = ShortcutAction::ToggleCommandBar;
    let sidebar = ShortcutAction::ToggleLeftSidebar;
    let mut shortcuts = original.shortcuts.clone();
    shortcuts.set(bar, ShortcutBinding::ctrl_shift(Key::K));
    let changes = shortcuts.changes_since(&original.shortcuts).collect();
    let guard = db.test_hold_writer();
    writer.submit(changes).unwrap();
    let mut prefs = original.explorer_preferences;
    prefs.hide_command_bar = true;
    let last = writer.submit(vec![prefs.command_bar_preference()]).unwrap();
    drop(guard);
    assert!(writer.wait(last, Duration::from_secs(2)));

    let mut older = original.shortcuts.clone();
    assert_eq!(older.changes_since(&original.shortcuts).count(), 0);
    older.set(sidebar, ShortcutBinding::ctrl_shift(Key::J));
    let mut older_writer = PreferenceWriter::new(db.clone()).unwrap();
    let id = older_writer
        .submit(older.changes_since(&original.shortcuts).collect())
        .unwrap();
    assert!(older_writer.wait(id, Duration::from_secs(2)));
    let restored = StartupPreferences::load(&db);
    assert!(restored.explorer_preferences.hide_command_bar);
    assert_eq!(restored.shortcuts.get(bar), shortcuts.get(bar));
    assert_eq!(restored.shortcuts.get(sidebar), older.get(sidebar));

    let mut reset = restored.shortcuts.clone();
    reset.reset(bar).unwrap();
    let changes = reset.changes_since(&restored.shortcuts).collect::<Vec<_>>();
    assert_eq!(changes, [(bar.preference_key(), "Ctrl+Shift+B".into())]);
    let id = writer.submit(changes).unwrap();
    assert!(writer.wait(id, Duration::from_secs(2)));
    assert_eq!(StartupPreferences::load(&db).shortcuts, reset);
}

#[test]
fn freeing_the_legacy_command_bar_binding_keeps_the_displayed_alternative_after_restart() {
    use super::shortcuts::ShortcutAction;

    let db = Arc::new(AppStateDb::new_in_memory().unwrap());
    let mut writer = PreferenceWriter::new(db.clone()).unwrap();
    let legacy = ShortcutAction::GlobalSearch;
    let bar = ShortcutAction::ToggleCommandBar;
    db.set_preference(legacy.preference_key(), "Ctrl+Shift+B")
        .unwrap();
    let initial = StartupPreferences::load(&db).shortcuts;
    assert!(!initial.is_default(bar));
    let mut edited = initial.clone();
    edited.reset(legacy).unwrap();
    let id = writer
        .submit(edited.changes_since(&initial).collect())
        .unwrap();
    assert!(writer.wait(id, Duration::from_secs(2)));
    let restored = StartupPreferences::load(&db).shortcuts;
    assert_eq!(restored.get(bar), edited.get(bar));
    assert!(restored.is_default(legacy));

    let mut reset = restored.clone();
    reset.reset_all();
    let id = writer
        .submit(reset.changes_since(&restored).collect())
        .unwrap();
    assert!(writer.wait(id, Duration::from_secs(2)));
    assert_eq!(StartupPreferences::load(&db).shortcuts, reset);
}

#[test]
fn explicit_command_bar_edits_override_the_legacy_alternative_in_the_same_write() {
    use super::shortcuts::{ShortcutAction, ShortcutBinding};
    use eframe::egui::Key;

    for reset_all in [false, true] {
        let db = Arc::new(AppStateDb::new_in_memory().unwrap());
        let mut writer = PreferenceWriter::new(db.clone()).unwrap();
        let legacy = ShortcutAction::GlobalSearch;
        let bar = ShortcutAction::ToggleCommandBar;
        db.set_preference(legacy.preference_key(), "Ctrl+Shift+B")
            .unwrap();
        db.set_preference(bar.preference_key(), "F2").unwrap();
        let initial = StartupPreferences::load(&db).shortcuts;
        assert_eq!(initial.get(legacy), bar.default_binding());
        let mut edited = initial.clone();
        if reset_all {
            edited.reset_all();
        } else {
            edited.set(bar, ShortcutBinding::ctrl_shift(Key::K));
        }
        let id = writer
            .submit(edited.changes_since(&initial).collect())
            .unwrap();
        assert!(writer.wait(id, Duration::from_secs(2)));
        assert_eq!(StartupPreferences::load(&db).shortcuts, edited);
    }
}

#[test]
fn retrying_a_legacy_shortcut_edit_preserves_the_latest_command_bar_assignment() {
    use super::shortcuts::{ShortcutAction, ShortcutBinding};
    use eframe::egui::Key;

    let db = Arc::new(AppStateDb::new_in_memory().unwrap());
    let mut writer = PreferenceWriter::new(db.clone()).unwrap();
    let legacy = ShortcutAction::GlobalSearch;
    let bar = ShortcutAction::ToggleCommandBar;
    db.set_preference(legacy.preference_key(), "Ctrl+Shift+B")
        .unwrap();
    let initial = StartupPreferences::load(&db).shortcuts;
    let mut edited = initial.clone();
    edited.reset(legacy).unwrap();
    db.test_hold_writer()
        .execute_batch("PRAGMA query_only = ON")
        .unwrap();
    let id = writer
        .submit(edited.changes_since(&initial).collect())
        .unwrap();
    assert!(!writer.wait(id, Duration::from_secs(2)));
    assert!(db.get_preference(bar.preference_key()).is_none());
    db.test_hold_writer()
        .execute_batch("PRAGMA query_only = OFF")
        .unwrap();
    let custom = ShortcutBinding::ctrl_shift(Key::K);
    db.set_preference(bar.preference_key(), &custom.serialize())
        .unwrap();
    let retry = writer.retry_failed().unwrap();
    assert!(writer.wait(retry, Duration::from_secs(2)));
    let restored = StartupPreferences::load(&db).shortcuts;
    assert_eq!(restored.get(bar), custom);
    assert!(restored.is_default(legacy));
}

#[test]
fn changing_the_command_bar_keeps_sidebar_changes_from_another_window() {
    let db = Arc::new(AppStateDb::new_in_memory().unwrap());
    let mut window = StartupPreferences::load(&db).explorer_preferences;
    db.set_preferences_batch(&[SidebarMode::Compact.preference()])
        .unwrap();
    let mut writer = PreferenceWriter::new(db.clone()).unwrap();
    for hidden in [true, false] {
        // Force rapid clicks to share the pending write slot.
        let guard = db.test_hold_writer();
        for choice in [hidden, !hidden, hidden] {
            window.hide_command_bar = choice;
            writer
                .submit(vec![window.command_bar_preference()])
                .unwrap();
        }
        let last = writer
            .submit(vec![("upload_budget_ms", "5".into())])
            .unwrap();
        drop(guard);
        assert!(writer.wait(last, Duration::from_secs(2)));
        let restored = StartupPreferences::load(&db).explorer_preferences;
        assert_eq!(restored.hide_command_bar, hidden);
        assert_eq!(restored.sidebar_mode, SidebarMode::Compact);
    }
}

#[test]
fn retrying_the_command_bar_after_a_database_error_keeps_other_window_edits() {
    let db = Arc::new(AppStateDb::new_in_memory().unwrap());
    let mut window = StartupPreferences::load(&db).explorer_preferences;
    let mut writer = PreferenceWriter::new(db.clone()).unwrap();
    window.hide_command_bar = true;
    db.test_hold_writer()
        .execute_batch("PRAGMA query_only = ON")
        .unwrap();
    let failed = writer
        .submit(vec![window.command_bar_preference()])
        .unwrap();
    assert!(!writer.wait(failed, Duration::from_secs(2)));
    assert!(writer.has_pending());
    db.test_hold_writer()
        .execute_batch("PRAGMA query_only = OFF")
        .unwrap();
    db.set_preferences_batch(&[SidebarMode::Compact.preference()])
        .unwrap();
    assert!(writer.take_failure());
    let retry = writer.retry_failed().unwrap();
    assert!(writer.wait(retry, Duration::from_secs(2)));
    assert!(!writer.has_pending());
    assert!(writer.retry_failed().is_none());
    let restored = StartupPreferences::load(&db).explorer_preferences;
    assert!(restored.hide_command_bar);
    assert_eq!(restored.sidebar_mode, SidebarMode::Compact);
}

#[test]
fn saving_an_older_window_preserves_the_last_command_bar_choice() {
    let db = AppStateDb::new_in_memory().unwrap();
    for hidden in [true, false] {
        let older_window = StartupPreferences::load(&db).explorer_preferences;
        assert_ne!(older_window.hide_command_bar, hidden);
        let mut edited_window = older_window;
        edited_window.hide_command_bar = hidden;
        db.set_preferences_batch(&edited_window.preferences(true).collect::<Vec<_>>())
            .unwrap();
        db.set_preferences_batch(&older_window.preferences(false).collect::<Vec<_>>())
            .unwrap();
        assert_eq!(
            StartupPreferences::load(&db)
                .explorer_preferences
                .hide_command_bar,
            hidden
        );
    }
}

fn saved_workspace_preferences() -> StartupPreferences {
    let db = AppStateDb::new_in_memory().unwrap();
    db.set_preference("language", "en").unwrap();
    db.set_preference("dual_panel_enabled", "true").unwrap();
    db.set_preference("dual_panel_inactive_path", r"D:\Documents")
        .unwrap();
    db.set_preference("active_tag_filter", "1").unwrap();
    let mut tabs = crate::tabs::TabManager::new();
    tabs.new_tab_at(r"D:\Videos");
    let session = crate::tabs::TabManagerSession::from_tab_manager(&tabs);
    db.set_preference("tab_session", &session.to_json().unwrap())
        .unwrap();
    StartupPreferences::load(&db)
}

#[test]
fn fixed_location_skips_both_saved_session_and_legacy_panels() {
    let temp = tempfile::tempdir().unwrap();
    for location in [
        StartupLocation::Computer,
        StartupLocation::Documents,
        StartupLocation::UserProfile,
        StartupLocation::Custom,
    ] {
        let mut prefs = saved_workspace_preferences();
        prefs.startup_location = location;
        prefs.startup_custom_path = temp.path().to_string_lossy().into_owned();
        let expected = location.resolve(&prefs.startup_custom_path);
        assert_eq!(prefs.prepare_fixed_startup(None), expected);
        assert!(prefs.saved_tab_session.is_none());
        assert!(!prefs.dual_panel_enabled);
        assert!(prefs.dual_panel_inactive_path.is_none());
        assert!(prefs.active_tag_filter.is_none());
    }
}

#[test]
fn previous_session_preserves_tabs_panels_and_tag_filter() {
    let mut prefs = saved_workspace_preferences();
    assert_eq!(prefs.prepare_fixed_startup(None), None);
    assert_eq!(
        prefs
            .saved_tab_session
            .unwrap()
            .into_tab_manager()
            .tabs
            .len(),
        2
    );
    assert!(prefs.dual_panel_enabled);
    assert!(prefs.dual_panel_inactive_path.is_some());
    assert_eq!(prefs.active_tag_filter, Some(1));
}

#[test]
fn shell_folder_takes_priority_in_fixed_location_mode() {
    let mut prefs = saved_workspace_preferences();
    prefs.startup_location = StartupLocation::Computer;
    assert_eq!(
        prefs.prepare_fixed_startup(Some(r"D:\Documents")),
        Some(r"D:\Documents".to_owned())
    );
    assert!(prefs.saved_tab_session.is_none());
    assert!(!prefs.dual_panel_enabled);
}

#[test]
fn startup_and_date_preferences_default_and_load_saved_values() {
    let db = AppStateDb::new_in_memory().unwrap();
    db.set_preference("language", "en").unwrap();
    let defaults = StartupPreferences::load(&db);
    assert_eq!(defaults.startup_location, StartupLocation::PreviousSession);
    assert!(defaults.startup_custom_path.is_empty());
    assert_eq!(defaults.date_format, DateFormat::DayMonthYear);
    for location in [
        StartupLocation::Computer,
        StartupLocation::Documents,
        StartupLocation::UserProfile,
        StartupLocation::Custom,
    ] {
        db.set_preference("startup_location", location.preference_value())
            .unwrap();
        assert_eq!(StartupPreferences::load(&db).startup_location, location);
    }
    for format in [
        DateFormat::DayMonthYear,
        DateFormat::MonthDayYear,
        DateFormat::YearMonthDay,
    ] {
        db.set_preference("date_format", format.preference_value())
            .unwrap();
        assert_eq!(StartupPreferences::load(&db).date_format, format);
    }
    db.set_preference("startup_custom_path", r"D:\Documents\Project")
        .unwrap();
    assert_eq!(
        StartupPreferences::load(&db).startup_custom_path,
        r"D:\Documents\Project"
    );
    db.set_preference("startup_location", "invalid").unwrap();
    db.set_preference("date_format", "invalid").unwrap();
    let invalid = StartupPreferences::load(&db);
    assert_eq!(invalid.startup_location, StartupLocation::PreviousSession);
    assert_eq!(invalid.date_format, DateFormat::DayMonthYear);
}

#[test]
fn tab_layout_preferences_restore_without_changing_sidebar_or_startup() {
    use super::tab_preferences::TabLayout;
    let db = AppStateDb::new_in_memory().unwrap();
    db.set_preference("language", "en").unwrap();
    db.set_preference("sidebar_mode", "compact").unwrap();
    db.set_preference("startup_location", "documents").unwrap();
    let mut layout = TabLayout {
        vertical: true,
        left_of_sidebar: true,
        compact: true,
        expand_on_hover: true,
        expanded_width: 232,
    };
    for vertical in [true, false, true] {
        layout.vertical = vertical;
        db.set_preferences_batch(&layout.preferences()).unwrap();
        let restored = StartupPreferences::load(&db);
        assert_eq!(restored.tab_preferences.layout, layout);
        assert_eq!(restored.startup_location, StartupLocation::Documents);
        assert_eq!(
            restored.explorer_preferences.sidebar_mode,
            SidebarMode::Compact
        );
    }
}

#[test]
fn tab_preferences_load_independently_from_startup_location() {
    use super::tab_preferences::{ArchiveOpenMode, NewTabLocation};
    let db = AppStateDb::new_in_memory().unwrap();
    db.set_preference("language", "en").unwrap();
    let defaults = StartupPreferences::load(&db);
    assert_eq!(defaults.tab_preferences.location, NewTabLocation::Current);
    assert_eq!(
        defaults.tab_preferences.archive_open,
        ArchiveOpenMode::CurrentTab
    );
    assert!(defaults.tab_preferences.activate_new_tabs);
    assert!(!defaults.tab_preferences.reuse_open_tabs);
    db.set_preference("startup_location", "documents").unwrap();
    db.set_preference("new_tab_location", "custom").unwrap();
    db.set_preference("new_tab_custom_path", r"D:\Documents\Project")
        .unwrap();
    db.set_preference("archive_open_mode", "default_app")
        .unwrap();
    db.set_preference("activate_new_tabs", "false").unwrap();
    db.set_preference("reuse_open_tabs", "true").unwrap();
    let loaded = StartupPreferences::load(&db);
    assert_eq!(loaded.startup_location, StartupLocation::Documents);
    assert_eq!(loaded.tab_preferences.location, NewTabLocation::Custom);
    assert_eq!(loaded.tab_preferences.custom_path, r"D:\Documents\Project");
    assert_eq!(
        loaded.tab_preferences.archive_open,
        ArchiveOpenMode::DefaultApp
    );
    assert!(!loaded.tab_preferences.activate_new_tabs);
    assert!(loaded.tab_preferences.reuse_open_tabs);
    db.set_preference("new_tab_location", "invalid").unwrap();
    assert_eq!(
        StartupPreferences::load(&db).tab_preferences.location,
        NewTabLocation::Current
    );
}
