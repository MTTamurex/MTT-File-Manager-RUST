use std::collections::HashMap;

/// Window presentation only. The expanded width survives compact and horizontal mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabLayout {
    pub vertical: bool,
    pub left_of_sidebar: bool,
    pub compact: bool,
    pub expand_on_hover: bool,
    pub expanded_width: u16,
}

impl Default for TabLayout {
    fn default() -> Self {
        Self {
            vertical: false,
            left_of_sidebar: false,
            compact: false,
            expand_on_hover: false,
            expanded_width: 184,
        }
    }
}

impl TabLayout {
    pub const MIN_WIDTH: u16 = 140;
    pub const MAX_WIDTH: u16 = 360;
    pub const COMPACT_WIDTH: f32 = 46.0;

    pub fn docked_width(self) -> f32 {
        if !self.vertical {
            0.0
        } else if self.compact {
            Self::COMPACT_WIDTH
        } else {
            f32::from(self.expanded_width)
        }
    }

    pub(super) fn load(prefs: &HashMap<String, String>) -> Self {
        let value = |key: &str| prefs.get(key).map(String::as_str);
        Self {
            vertical: value("tab_orientation") == Some("vertical"),
            left_of_sidebar: value("vertical_tabs_placement") == Some("left"),
            compact: value("vertical_tabs_mode") == Some("compact"),
            expand_on_hover: value("vertical_tabs_expand_on_hover") == Some("true"),
            expanded_width: value("vertical_tabs_width")
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or_else(|| Self::default().expanded_width)
                .clamp(Self::MIN_WIDTH, Self::MAX_WIDTH),
        }
    }

    pub fn preferences(self) -> Vec<(&'static str, String)> {
        vec![
            (
                "tab_orientation",
                if self.vertical {
                    "vertical"
                } else {
                    "horizontal"
                }
                .into(),
            ),
            (
                "vertical_tabs_placement",
                if self.left_of_sidebar {
                    "left"
                } else {
                    "right"
                }
                .into(),
            ),
            (
                "vertical_tabs_mode",
                if self.compact { "compact" } else { "expanded" }.into(),
            ),
            (
                "vertical_tabs_expand_on_hover",
                self.expand_on_hover.to_string(),
            ),
            ("vertical_tabs_width", self.expanded_width.to_string()),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tab_preferences::TabPreferences;

    #[test]
    fn old_profiles_and_bad_widths_have_safe_defaults() {
        let layout = TabPreferences::load(&HashMap::new()).layout;
        assert_eq!(layout, TabLayout::default());
        assert_eq!(layout.docked_width(), 0.0);
        for (value, expected) in [("NaN", 184), ("0", 140), ("5000", 360)] {
            let prefs = HashMap::from([("vertical_tabs_width".into(), value.into())]);
            assert_eq!(TabLayout::load(&prefs).expanded_width, expected);
        }
    }

    #[test]
    fn hidden_options_survive_orientation_changes_and_restart() {
        let mut layout = TabLayout {
            vertical: true,
            left_of_sidebar: true,
            compact: true,
            expand_on_hover: true,
            expanded_width: 218,
        };
        for (vertical, compact, width) in
            [(true, true, 46.0), (false, true, 0.0), (true, false, 218.0)]
        {
            layout.vertical = vertical;
            layout.compact = compact;
            let prefs = layout
                .preferences()
                .into_iter()
                .map(|(k, v)| (k.into(), v))
                .collect();
            let restored = TabPreferences::load(&prefs).layout;
            assert_eq!(restored, layout);
            assert_eq!(restored.docked_width(), width);
        }
    }
}
