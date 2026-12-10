//! Parts of the app where a third-party icon pack can be switched on or off.

/// One place in the app that draws icons. An area left off keeps the Windows
/// shell icons or the app's default artwork.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IconArea {
    /// Files in the lists and item panels (details, Properties, search, drag).
    Files,
    /// Folders in the lists and item panels.
    Folders,
    /// Drives, network, cloud, This PC and Recycle Bin inside the lists and item panels.
    ListPlaces,
    /// Folder tree, drives, pinned folders, network, cloud and Recycle Bin in the sidebar.
    Sidebar,
    /// Tabs and the Quick Access bar.
    Tabs,
    /// Toolbar, context menus, settings and other interface buttons.
    Buttons,
    /// Pin, eject, sync status, tags and notification symbols.
    Symbols,
    /// The system tray menu.
    Tray,
}

impl IconArea {
    pub const ALL: [Self; 8] = [
        Self::Files,
        Self::Folders,
        Self::ListPlaces,
        Self::Sidebar,
        Self::Tabs,
        Self::Buttons,
        Self::Symbols,
        Self::Tray,
    ];

    pub fn preference(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Folders => "folders",
            Self::ListPlaces => "list_places",
            Self::Sidebar => "sidebar",
            Self::Tabs => "tabs",
            Self::Buttons => "buttons",
            Self::Symbols => "symbols",
            Self::Tray => "tray",
        }
    }

    fn bit(self) -> u8 {
        1 << Self::ALL.iter().position(|area| *area == self).unwrap_or(0)
    }
}

/// Set of areas that use the selected icon pack. All areas by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct IconAreas(u8);

impl Default for IconAreas {
    fn default() -> Self {
        Self::ALL
    }
}

impl IconAreas {
    pub const PREFERENCE_KEY: &'static str = "icon_pack_areas";
    pub const ALL: Self = Self(u8::MAX);
    pub const NONE: Self = Self(0);

    pub fn contains(self, area: IconArea) -> bool {
        self.0 & area.bit() != 0
    }

    pub fn set(&mut self, area: IconArea, enabled: bool) {
        if enabled {
            self.0 |= area.bit();
        } else {
            self.0 &= !area.bit();
        }
    }

    /// Comma-separated list of the enabled areas.
    pub fn preference(self) -> String {
        IconArea::ALL
            .into_iter()
            .filter(|area| self.contains(*area))
            .map(IconArea::preference)
            .collect::<Vec<_>>()
            .join(",")
    }

    /// Unknown names are ignored, so an empty value turns every area off.
    pub fn from_preference(value: &str) -> Self {
        let mut areas = Self::NONE;
        for name in value.split(',').map(str::trim) {
            if let Some(area) = IconArea::ALL.into_iter().find(|a| a.preference() == name) {
                areas.set(area, true);
            }
        }
        areas
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_area_is_on_by_default_and_toggles_alone() {
        let mut areas = IconAreas::default();
        assert!(IconArea::ALL.into_iter().all(|area| areas.contains(area)));
        areas.set(IconArea::Buttons, false);
        for area in IconArea::ALL {
            assert_eq!(areas.contains(area), area != IconArea::Buttons, "{area:?}");
        }
        areas.set(IconArea::Buttons, true);
        assert_eq!(areas, IconAreas::ALL);
    }

    #[test]
    fn preferences_round_trip() {
        let mut areas = IconAreas::ALL;
        areas.set(IconArea::Files, false);
        areas.set(IconArea::Tray, false);
        assert_eq!(IconAreas::from_preference(&areas.preference()), areas);
        assert_eq!(
            IconAreas::from_preference(&IconAreas::ALL.preference()),
            IconAreas::ALL
        );
        assert_eq!(IconAreas::from_preference(""), IconAreas::NONE);
        assert_eq!(
            IconAreas::from_preference("folders, unknown"),
            IconAreas::from_preference("folders")
        );
    }
}
