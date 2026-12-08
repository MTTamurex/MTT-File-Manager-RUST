//! Optional colors for the modified-date column by how recent the date is,
//! so files changed a moment ago stand out. Unset colors keep theme-aware
//! defaults.
use eframe::egui::{self, Color32};

/// Stores whether the option is on, kept apart from the colors so the
/// original setting carries over.
pub(crate) const PREFERENCE_KEY: &str = "date_age_colors_enabled";
pub(crate) const COLORS_PREFERENCE_KEY: &str = "date_age_colors";

const HOUR: u64 = 60 * 60;
const DAY: u64 = 24 * HOUR;
const WEEK: u64 = 7 * DAY;

/// Within the last hour, day or week.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Age {
    Hour,
    Day,
    Week,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct DateAgePreferences {
    #[serde(skip)]
    pub enabled: bool,
    pub hour_color: Option<[u8; 3]>,
    pub day_color: Option<[u8; 3]>,
    pub week_color: Option<[u8; 3]>,
}

impl DateAgePreferences {
    pub(crate) fn load(enabled: Option<&str>, colors: Option<&str>) -> Self {
        let mut preferences: Self = colors
            .and_then(|value| serde_json::from_str(value).ok())
            .unwrap_or_default();
        preferences.enabled = enabled == Some("true");
        preferences
    }

    /// The colors as JSON; `enabled` is saved under its own key.
    pub(crate) fn serialize_colors(self) -> String {
        serde_json::to_string(&self).expect("date age colors are JSON serializable")
    }

    pub(crate) fn custom_color_mut(&mut self, age: Age) -> &mut Option<[u8; 3]> {
        match age {
            Age::Hour => &mut self.hour_color,
            Age::Day => &mut self.day_color,
            Age::Week => &mut self.week_color,
        }
    }

    pub(crate) fn color(self, age: Age, dark: bool) -> Color32 {
        let custom = match age {
            Age::Hour => self.hour_color,
            Age::Day => self.day_color,
            Age::Week => self.week_color,
        };
        let [r, g, b] = custom.unwrap_or(match (age, dark) {
            (Age::Hour, true) => [240, 130, 80],
            (Age::Hour, false) => [190, 75, 20],
            (Age::Day, true) => [110, 200, 120],
            (Age::Day, false) => [25, 125, 55],
            (Age::Week, true) => [120, 170, 245],
            (Age::Week, false) => [30, 95, 195],
        });
        Color32::from_rgb(r, g, b)
    }
}

pub(crate) fn remember(ctx: &egui::Context, preferences: DateAgePreferences) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(PREFERENCE_KEY), preferences));
    ctx.request_repaint();
}

fn age(modified: u64, now: u64) -> Option<Age> {
    if modified == 0 || modified > now {
        return None;
    }
    match now - modified {
        elapsed if elapsed < HOUR => Some(Age::Hour),
        elapsed if elapsed < DAY => Some(Age::Day),
        elapsed if elapsed < WEEK => Some(Age::Week),
        _ => None,
    }
}

/// The color for a modified date (Unix seconds), or `default` when the option
/// is off or the date is older than a week.
pub(crate) fn date_color(ctx: &egui::Context, modified: u64, default: Color32) -> Color32 {
    let preferences = ctx
        .data(|data| data.get_temp::<DateAgePreferences>(egui::Id::new(PREFERENCE_KEY)))
        .unwrap_or_default();
    if !preferences.enabled {
        return default;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let dark = ctx.global_style().visuals.dark_mode;
    age(modified, now).map_or(default, |age| preferences.color(age, dark))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_fall_into_hour_day_and_week_bands() {
        let now = 10 * WEEK;
        assert_eq!(age(now - 60, now), Some(Age::Hour));
        assert_eq!(age(now - 2 * HOUR, now), Some(Age::Day));
        assert_eq!(age(now - 3 * DAY, now), Some(Age::Week));
        assert_eq!(age(now - 8 * DAY, now), None);
    }

    #[test]
    fn unknown_and_future_dates_keep_the_default_color() {
        assert_eq!(age(0, 100), None);
        assert_eq!(age(200, 100), None);
    }

    #[test]
    fn preference_defaults_to_off_with_theme_colors() {
        assert_eq!(
            DateAgePreferences::load(None, None),
            DateAgePreferences::default()
        );
        assert!(DateAgePreferences::load(Some("true"), None).enabled);
        assert_eq!(
            DateAgePreferences::default().color(Age::Hour, true),
            Color32::from_rgb(240, 130, 80)
        );
    }

    #[test]
    fn custom_colors_round_trip_and_override_defaults() {
        let preferences = DateAgePreferences {
            enabled: true,
            hour_color: Some([10, 20, 30]),
            day_color: None,
            week_color: Some([40, 50, 60]),
        };
        let loaded = DateAgePreferences::load(Some("true"), Some(&preferences.serialize_colors()));
        assert_eq!(loaded, preferences);
        assert_eq!(
            loaded.color(Age::Hour, false),
            Color32::from_rgb(10, 20, 30)
        );
        assert_eq!(
            loaded.color(Age::Day, false),
            Color32::from_rgb(25, 125, 55)
        );
        assert_eq!(
            DateAgePreferences::load(Some("true"), Some("invalid")),
            DateAgePreferences {
                enabled: true,
                ..Default::default()
            }
        );
    }
}
