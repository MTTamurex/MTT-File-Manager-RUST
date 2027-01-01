use super::StartupPreferences;
use crate::infrastructure::app_state_db::AppStateDb;
use crate::ui::item_border_colors::{ItemBorderColors, PREFERENCE_KEY};

#[test]
fn item_border_colors_load_saved_choices_and_recover_from_invalid_data() {
    let db = AppStateDb::new_in_memory().unwrap();
    db.set_preference("language", "en").unwrap();
    let load = || StartupPreferences::load(&db).item_border_colors;
    assert_eq!(load(), ItemBorderColors::default());

    let colors = ItemBorderColors {
        selection: Some([20, 180, 120]),
        hover: Some([240, 140, 0]),
    };
    db.set_preference(PREFERENCE_KEY, &colors.serialize())
        .unwrap();
    assert_eq!(load(), colors);

    db.set_preference(PREFERENCE_KEY, r#"{"hover":[240,140,0]}"#)
        .unwrap();
    assert_eq!(
        load(),
        ItemBorderColors {
            selection: None,
            ..colors
        }
    );
    db.set_preference(PREFERENCE_KEY, "invalid").unwrap();
    assert_eq!(load(), ItemBorderColors::default());
}
