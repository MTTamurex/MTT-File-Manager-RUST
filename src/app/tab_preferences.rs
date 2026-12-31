use super::startup_location::StartupLocation;
use std::collections::HashMap;

mod layout;
pub(crate) use layout::TabLayout;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NewTabLocation {
    #[default]
    Current,
    Computer,
    Documents,
    UserProfile,
    Custom,
}

impl NewTabLocation {
    pub fn from_preference(value: &str) -> Self {
        match value {
            "computer" => Self::Computer,
            "documents" => Self::Documents,
            "user_profile" => Self::UserProfile,
            "custom" => Self::Custom,
            _ => Self::Current,
        }
    }

    pub fn preference_value(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Computer => "computer",
            Self::Documents => "documents",
            Self::UserProfile => "user_profile",
            Self::Custom => "custom",
        }
    }

    pub fn resolve(self, current: &str, custom: &str) -> String {
        let location = match self {
            Self::Current => return current.to_owned(),
            Self::Computer => StartupLocation::Computer,
            Self::Documents => StartupLocation::Documents,
            Self::UserProfile => StartupLocation::UserProfile,
            Self::Custom => StartupLocation::Custom,
        };
        location.resolve(custom).expect("fixed locations resolve")
    }
}

/// What an explicit open (double-click, Enter, "Open") does with an archive file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArchiveOpenMode {
    #[default]
    CurrentTab,
    NewTab,
    DefaultApp,
}

impl ArchiveOpenMode {
    pub fn from_preference(value: &str) -> Option<Self> {
        match value {
            "current_tab" => Some(Self::CurrentTab),
            "new_tab" => Some(Self::NewTab),
            "default_app" => Some(Self::DefaultApp),
            _ => None,
        }
    }

    pub fn preference_value(self) -> &'static str {
        match self {
            Self::CurrentTab => "current_tab",
            Self::NewTab => "new_tab",
            Self::DefaultApp => "default_app",
        }
    }
}

#[derive(Clone, Debug)]
pub struct TabPreferences {
    pub(crate) layout: TabLayout,
    pub(crate) layout_dirty: bool,
    pub location: NewTabLocation,
    pub custom_path: String,
    pub archive_open: ArchiveOpenMode,
    pub activate_new_tabs: bool,
    pub reuse_open_tabs: bool,
}

impl Default for TabPreferences {
    fn default() -> Self {
        Self {
            layout: TabLayout::default(),
            layout_dirty: false,
            location: NewTabLocation::default(),
            custom_path: String::new(),
            archive_open: ArchiveOpenMode::default(),
            activate_new_tabs: true,
            reuse_open_tabs: false,
        }
    }
}

impl TabPreferences {
    pub fn should_activate_new_tab(&self, ctrl: bool) -> bool {
        self.activate_new_tabs != ctrl
    }

    /// A candidate only: physical file classification happens off the UI thread.
    pub fn archive_activation_candidate(&self, path: &str) -> bool {
        self.archive_open == ArchiveOpenMode::NewTab
            && crate::domain::file_entry::is_archive_extension(path)
    }

    /// A candidate only, like `archive_activation_candidate`.
    pub fn opens_archives_externally(&self, path: &str) -> bool {
        self.archive_open == ArchiveOpenMode::DefaultApp
            && crate::domain::file_entry::is_archive_extension(path)
    }

    fn load_archive_open(prefs: &HashMap<String, String>) -> ArchiveOpenMode {
        if let Some(mode) = prefs
            .get("archive_open_mode")
            .and_then(|value| ArchiveOpenMode::from_preference(value))
        {
            return mode;
        }
        // Profiles saved before the selector kept only the new-tab toggle.
        if prefs
            .get("archives_in_new_tab")
            .is_some_and(|v| v == "true")
        {
            ArchiveOpenMode::NewTab
        } else {
            ArchiveOpenMode::CurrentTab
        }
    }

    pub fn load(prefs: &HashMap<String, String>) -> Self {
        Self {
            layout: TabLayout::load(prefs),
            layout_dirty: false,
            location: NewTabLocation::from_preference(
                prefs
                    .get("new_tab_location")
                    .map(String::as_str)
                    .unwrap_or_default(),
            ),
            custom_path: prefs
                .get("new_tab_custom_path")
                .cloned()
                .unwrap_or_default(),
            archive_open: Self::load_archive_open(prefs),
            activate_new_tabs: prefs.get("activate_new_tabs").is_none_or(|v| v != "false"),
            reuse_open_tabs: prefs.get("reuse_open_tabs").is_some_and(|v| v == "true"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::special_paths::{COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID};

    #[test]
    fn reuse_requires_explicit_opt_in() {
        assert!(!TabPreferences::default().reuse_open_tabs);
        for value in [None, Some("false"), Some("invalid"), Some("true")] {
            let prefs = value
                .map(|v| ("reuse_open_tabs".to_owned(), v.to_owned()))
                .into_iter()
                .collect();
            assert_eq!(
                TabPreferences::load(&prefs).reuse_open_tabs,
                value == Some("true")
            );
        }
    }

    #[test]
    fn ctrl_reverses_focus_preference_and_existing_profiles_default_to_activation() {
        assert!(TabPreferences::load(&HashMap::new()).activate_new_tabs);
        for enabled in [false, true] {
            let prefs = TabPreferences {
                activate_new_tabs: enabled,
                ..Default::default()
            };
            assert_eq!(prefs.should_activate_new_tab(false), enabled);
            assert_eq!(prefs.should_activate_new_tab(true), !enabled);
        }
    }

    #[test]
    fn destinations_preserve_virtual_locations_and_fall_back_for_missing_folders() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("missing");
        assert_eq!(
            NewTabLocation::Current.resolve(RECYCLE_BIN_VIEW_ID, ""),
            RECYCLE_BIN_VIEW_ID
        );
        assert_eq!(NewTabLocation::Computer.resolve("", ""), COMPUTER_VIEW_ID);
        assert_eq!(
            NewTabLocation::Custom.resolve("", &missing.to_string_lossy()),
            COMPUTER_VIEW_ID
        );
        assert_eq!(
            NewTabLocation::Custom.resolve("", &temp.path().to_string_lossy()),
            temp.path().to_string_lossy()
        );
    }

    #[test]
    fn archive_candidates_do_not_require_filesystem_access() {
        let mut prefs = TabPreferences::default();
        assert!(!prefs.archive_activation_candidate(r"\\server\share\sample.ZIP"));
        assert!(!prefs.opens_archives_externally(r"\\server\share\sample.ZIP"));
        prefs.archive_open = ArchiveOpenMode::NewTab;
        assert!(prefs.archive_activation_candidate(r"\\server\share\sample.ZIP"));
        assert!(!prefs.opens_archives_externally(r"\\server\share\sample.ZIP"));
        assert!(!prefs.archive_activation_candidate(r"\\server\share\sample.zip\inner"));
        assert!(!prefs.archive_activation_candidate("file.txt"));
        prefs.archive_open = ArchiveOpenMode::DefaultApp;
        assert!(prefs.opens_archives_externally(r"\\server\share\sample.7Z"));
        assert!(!prefs.archive_activation_candidate(r"\\server\share\sample.7Z"));
        assert!(!prefs.opens_archives_externally("file.txt"));
    }

    #[test]
    fn archive_mode_round_trips_and_migrates_the_legacy_toggle() {
        for mode in [
            ArchiveOpenMode::CurrentTab,
            ArchiveOpenMode::NewTab,
            ArchiveOpenMode::DefaultApp,
        ] {
            assert_eq!(
                ArchiveOpenMode::from_preference(mode.preference_value()),
                Some(mode)
            );
        }
        let load = |entries: &[(&str, &str)]| {
            let prefs = entries
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect();
            TabPreferences::load(&prefs).archive_open
        };
        assert_eq!(load(&[]), ArchiveOpenMode::CurrentTab);
        assert_eq!(
            load(&[("archives_in_new_tab", "true")]),
            ArchiveOpenMode::NewTab
        );
        assert_eq!(
            load(&[
                ("archives_in_new_tab", "true"),
                ("archive_open_mode", "default_app")
            ]),
            ArchiveOpenMode::DefaultApp
        );
        assert_eq!(
            load(&[("archive_open_mode", "invalid")]),
            ArchiveOpenMode::CurrentTab
        );
    }
}
