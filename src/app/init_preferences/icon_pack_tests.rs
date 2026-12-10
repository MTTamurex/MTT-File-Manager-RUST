use super::StartupPreferences;
use crate::domain::icon_area::{IconArea, IconAreas};
use crate::domain::icon_pack::{IconPack, IconWeight};
use crate::infrastructure::app_state_db::AppStateDb;

#[test]
fn icon_pack_loads_saved_choice_and_defaults_to_windows() {
    let db = AppStateDb::new_in_memory().unwrap();
    db.set_preference("language", "en").unwrap();
    assert_eq!(StartupPreferences::load(&db).icon_pack, IconPack::Windows);

    for pack in IconPack::ALL {
        db.set_preference(IconPack::PREFERENCE_KEY, pack.preference())
            .unwrap();
        assert_eq!(StartupPreferences::load(&db).icon_pack, pack);
    }

    db.set_preference(IconPack::PREFERENCE_KEY, "invalid")
        .unwrap();
    assert_eq!(StartupPreferences::load(&db).icon_pack, IconPack::Windows);
}

#[test]
fn icon_weight_loads_saved_choice_and_defaults_to_medium() {
    let db = AppStateDb::new_in_memory().unwrap();
    db.set_preference("language", "en").unwrap();
    assert_eq!(
        StartupPreferences::load(&db).icon_weight,
        IconWeight::Medium
    );

    for weight in IconWeight::ALL {
        db.set_preference(IconWeight::PREFERENCE_KEY, weight.preference())
            .unwrap();
        assert_eq!(StartupPreferences::load(&db).icon_weight, weight);
    }
}

#[test]
fn icon_areas_load_saved_choice_and_default_to_every_area() {
    let db = AppStateDb::new_in_memory().unwrap();
    db.set_preference("language", "en").unwrap();
    assert_eq!(StartupPreferences::load(&db).icon_areas, IconAreas::ALL);

    let mut areas = IconAreas::ALL;
    areas.set(IconArea::Files, false);
    areas.set(IconArea::Buttons, false);
    db.set_preference(IconAreas::PREFERENCE_KEY, &areas.preference())
        .unwrap();
    assert_eq!(StartupPreferences::load(&db).icon_areas, areas);
}
