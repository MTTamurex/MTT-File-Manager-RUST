use super::StartupPreferences;
use crate::infrastructure::app_state_db::AppStateDb;
use crate::ui::drive_usage_colors::{DriveUsageColors, PREFERENCE_KEY};

#[test]
fn drive_usage_colors_default_and_load_saved_choice() {
    let db = AppStateDb::new_in_memory().unwrap();
    db.set_preference("language", "en").unwrap();
    assert_eq!(
        StartupPreferences::load(&db).drive_usage_colors,
        DriveUsageColors::default()
    );

    let colors = DriveUsageColors {
        normal: Some([20, 180, 120]),
        critical: Some([240, 140, 0]),
    };
    db.set_preference(PREFERENCE_KEY, &colors.serialize())
        .unwrap();
    assert_eq!(StartupPreferences::load(&db).drive_usage_colors, colors);
}
