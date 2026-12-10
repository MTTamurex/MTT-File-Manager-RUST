use super::StartupPreferences;
use crate::infrastructure::app_state_db::AppStateDb;
use crate::ui::media_previews::{FOLDER_PREVIEWS_KEY, THUMBNAILS_KEY};

#[test]
fn thumbnails_and_folder_previews_default_on_and_load_saved_choice() {
    let db = AppStateDb::new_in_memory().unwrap();
    db.set_preference("language", "en").unwrap();
    let prefs = StartupPreferences::load(&db);
    assert!(prefs.show_thumbnails);
    assert!(prefs.show_folder_previews);

    db.set_preference(THUMBNAILS_KEY, "false").unwrap();
    let prefs = StartupPreferences::load(&db);
    assert!(!prefs.show_thumbnails);
    assert!(prefs.show_folder_previews);

    db.set_preference(FOLDER_PREVIEWS_KEY, "false").unwrap();
    assert!(!StartupPreferences::load(&db).show_folder_previews);
}
