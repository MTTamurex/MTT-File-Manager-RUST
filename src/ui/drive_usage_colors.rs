//! Customisable colours of the disk space bars (normal use and above the
//! critical ratio). Unset colours keep the defaults.
use crate::ui::theme::{DRIVE_USAGE_CRITICAL_COLOR, DRIVE_USAGE_NORMAL_COLOR};
use eframe::egui::{self, Color32};

pub(crate) const PREFERENCE_KEY: &str = "drive_usage_colors";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct DriveUsageColors {
    pub normal: Option<[u8; 3]>,
    pub critical: Option<[u8; 3]>,
}

impl DriveUsageColors {
    pub(crate) fn load(value: Option<&str>) -> Self {
        value
            .and_then(|value| serde_json::from_str(value).ok())
            .unwrap_or_default()
    }

    pub(crate) fn serialize(self) -> String {
        serde_json::to_string(&self).expect("drive usage colors are JSON serializable")
    }

    pub(crate) fn normal(self) -> Color32 {
        self.normal
            .map(|[r, g, b]| Color32::from_rgb(r, g, b))
            .unwrap_or(DRIVE_USAGE_NORMAL_COLOR)
    }

    pub(crate) fn critical(self) -> Color32 {
        self.critical
            .map(|[r, g, b]| Color32::from_rgb(r, g, b))
            .unwrap_or(DRIVE_USAGE_CRITICAL_COLOR)
    }

    pub(crate) fn is_customized(self) -> bool {
        self != Self::default()
    }
}

pub(crate) fn remember(ctx: &egui::Context, colors: DriveUsageColors) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(PREFERENCE_KEY), colors));
    ctx.request_repaint();
}

pub(crate) fn current(ctx: &egui::Context) -> DriveUsageColors {
    ctx.data(|data| data.get_temp(egui::Id::new(PREFERENCE_KEY)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_keep_the_built_in_colors() {
        let colors = DriveUsageColors::default();
        assert_eq!(colors.normal(), DRIVE_USAGE_NORMAL_COLOR);
        assert_eq!(colors.critical(), DRIVE_USAGE_CRITICAL_COLOR);
        assert!(!colors.is_customized());
        assert_eq!(DriveUsageColors::load(None), colors);
        assert_eq!(DriveUsageColors::load(Some("not json")), colors);
    }

    #[test]
    fn custom_colors_round_trip_and_override_defaults() {
        let colors = DriveUsageColors {
            normal: Some([10, 200, 90]),
            critical: None,
        };
        assert_eq!(DriveUsageColors::load(Some(&colors.serialize())), colors);
        assert_eq!(colors.normal(), Color32::from_rgb(10, 200, 90));
        assert_eq!(colors.critical(), DRIVE_USAGE_CRITICAL_COLOR);
        assert!(colors.is_customized());
    }
}
