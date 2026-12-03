//! Optional colors for the modified-date column by how recent the date is,
//! so files changed a moment ago stand out.
use eframe::egui::{self, Color32};

pub(crate) const PREFERENCE_KEY: &str = "date_age_colors_enabled";

const HOUR: u64 = 60 * 60;
const DAY: u64 = 24 * HOUR;
const WEEK: u64 = 7 * DAY;

pub(crate) fn from_preference(value: Option<&str>) -> bool {
    value == Some("true")
}

pub(crate) fn remember(ctx: &egui::Context, enabled: bool) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(PREFERENCE_KEY), enabled));
    ctx.request_repaint();
}

/// Within the last hour, day or week.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Age {
    Hour,
    Day,
    Week,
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
    let enabled = ctx
        .data(|data| data.get_temp::<bool>(egui::Id::new(PREFERENCE_KEY)))
        .unwrap_or(false);
    if !enabled {
        return default;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let dark = ctx.global_style().visuals.dark_mode;
    match age(modified, now) {
        Some(Age::Hour) if dark => Color32::from_rgb(240, 130, 80),
        Some(Age::Hour) => Color32::from_rgb(190, 75, 20),
        Some(Age::Day) if dark => Color32::from_rgb(110, 200, 120),
        Some(Age::Day) => Color32::from_rgb(25, 125, 55),
        Some(Age::Week) if dark => Color32::from_rgb(120, 170, 245),
        Some(Age::Week) => Color32::from_rgb(30, 95, 195),
        None => default,
    }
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
    fn preference_defaults_to_off() {
        assert!(!from_preference(None));
        assert!(from_preference(Some("true")));
    }
}
