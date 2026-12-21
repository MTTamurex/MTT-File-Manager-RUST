use super::StartupPreferences;
use crate::app::operations::preferences::writer::PreferenceWriter;
use crate::domain::window_effects::{
    BackgroundSource, Effect, ImageFit, WindowAppearance, WindowBackground, WindowEffects,
};
use crate::infrastructure::app_state_db::AppStateDb;
use std::{sync::Arc, time::Duration};

#[test]
fn window_effects_load_independently_of_every_theme() {
    let db = Arc::new(AppStateDb::new_in_memory().unwrap());
    db.set_preference("language", "en").unwrap();
    assert_eq!(
        StartupPreferences::load(&db).window_effects,
        WindowAppearance::default()
    );
    let prefs = WindowAppearance {
        effect: WindowEffects {
            kind: Effect::Glass,
            intensity: 73,
        },
        background: WindowBackground {
            source: BackgroundSource::Image,
            path: "image.png".into(),
            revision: 3,
            fit: ImageFit::Fit,
            blur: 24,
        },
    };
    let mut writer = PreferenceWriter::new(db.clone()).unwrap();
    writer.submit(vec![prefs.preference()]).unwrap();
    for theme in [
        "light",
        "dark",
        "dark_deep",
        "github_dark",
        "soft_graphite",
        "warm_ivory",
        "system",
    ] {
        let id = writer.submit(vec![("theme_mode", theme.into())]).unwrap();
        assert!(writer.wait(id, Duration::from_secs(2)));
        let loaded = StartupPreferences::load(&db);
        assert_eq!(loaded.theme_mode.preference(), theme);
        assert_eq!(loaded.window_effects, prefs);
    }
}
