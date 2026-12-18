//! How the left sidebar is shown, for the whole app.

use std::collections::HashMap;

const PREFERENCE_KEY: &str = "sidebar_mode";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarMode {
    /// The full sidebar, fixed beside the content.
    #[default]
    Normal,
    /// A narrow strip of icons, fixed beside the content.
    Compact,
    /// Hidden; the full sidebar opens over the content from the window edge.
    AutoHide,
}

impl SidebarMode {
    /// The mode the sidebar button and shortcut switch to.
    pub(crate) fn next(self) -> Self {
        match self {
            Self::Normal => Self::Compact,
            Self::Compact => Self::AutoHide,
            Self::AutoHide => Self::Normal,
        }
    }

    pub(crate) fn label(self) -> std::borrow::Cow<'static, str> {
        match self {
            Self::Normal => rust_i18n::t!("sidebar.mode_normal"),
            Self::Compact => rust_i18n::t!("sidebar.mode_compact"),
            Self::AutoHide => rust_i18n::t!("sidebar.mode_autohide"),
        }
    }

    /// The sidebar takes room beside the content and shows the drives.
    pub(crate) fn is_docked(self) -> bool {
        !matches!(self, Self::AutoHide)
    }

    pub(crate) const ALL: [Self; 3] = [Self::Normal, Self::Compact, Self::AutoHide];

    fn persisted_value(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Compact => "compact",
            Self::AutoHide => "autohide",
        }
    }

    fn from_persisted_value(value: &str) -> Option<Self> {
        match value {
            "normal" => Some(Self::Normal),
            "compact" => Some(Self::Compact),
            "autohide" => Some(Self::AutoHide),
            _ => None,
        }
    }

    pub(crate) fn load(prefs: &HashMap<String, String>) -> Self {
        prefs
            .get(PREFERENCE_KEY)
            .and_then(|value| Self::from_persisted_value(value))
            .unwrap_or_else(|| {
                // Before the three modes the sidebar was shown or hidden, and
                // a hidden sidebar now always opens from the window edge.
                let shown = prefs
                    .get("show_left_sidebar")
                    .is_none_or(|value| value != "false");
                if shown {
                    Self::Normal
                } else {
                    Self::AutoHide
                }
            })
    }

    pub(crate) fn preference(self) -> (&'static str, String) {
        (PREFERENCE_KEY, self.persisted_value().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefs(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn cycles_through_the_three_modes() {
        assert_eq!(SidebarMode::Normal.next(), SidebarMode::Compact);
        assert_eq!(SidebarMode::Compact.next(), SidebarMode::AutoHide);
        assert_eq!(SidebarMode::AutoHide.next(), SidebarMode::Normal);
    }

    #[test]
    fn saved_mode_round_trips() {
        for mode in SidebarMode::ALL {
            let (key, value) = mode.preference();
            assert_eq!(SidebarMode::load(&prefs(&[(key, &value)])), mode);
        }
    }

    #[test]
    fn settings_saved_before_the_modes_are_migrated() {
        assert_eq!(SidebarMode::load(&prefs(&[])), SidebarMode::Normal);
        for autohide in ["true", "false"] {
            assert_eq!(
                SidebarMode::load(&prefs(&[
                    ("show_left_sidebar", "true"),
                    ("autohide_left_sidebar", autohide),
                ])),
                SidebarMode::Normal
            );
            assert_eq!(
                SidebarMode::load(&prefs(&[
                    ("show_left_sidebar", "false"),
                    ("autohide_left_sidebar", autohide),
                ])),
                SidebarMode::AutoHide
            );
        }
        // The saved mode wins over the old switch.
        assert_eq!(
            SidebarMode::load(&prefs(&[
                ("sidebar_mode", "compact"),
                ("show_left_sidebar", "false"),
            ])),
            SidebarMode::Compact
        );
    }
}
