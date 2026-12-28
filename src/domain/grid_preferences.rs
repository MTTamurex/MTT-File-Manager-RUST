use super::folder_appearance::FolderPreviewStyle;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MediaBadge {
    #[default]
    Off,
    Icon,
    Extension,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GridDensity {
    #[default]
    Normal,
    Compact,
    Maximum,
}

impl GridDensity {
    pub(crate) fn spacing(self) -> f32 {
        match self {
            Self::Normal => 8.0,
            Self::Compact => 4.0,
            Self::Maximum => 2.0,
        }
    }

    /// Use the same logical width for layout and preview resolution requests.
    pub fn folder_width(self, size: f32) -> f32 {
        match self {
            Self::Normal => size * 0.85,
            Self::Compact => (size * 0.95).min(size - 6.0),
            Self::Maximum => size - 4.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GridPreferences {
    pub media_badge: MediaBadge,
    pub folder_style: FolderPreviewStyle,
    pub gallery: bool,
    pub density: GridDensity,
    pub show_folder_sizes: bool,
    pub show_file_sizes: bool,
}

impl GridPreferences {
    pub(crate) fn has_size_row(self) -> bool {
        self.show_file_sizes || self.show_folder_sizes
    }

    pub(crate) fn load(prefs: &HashMap<String, String>) -> Self {
        let get = |key: &str| prefs.get(key).map(String::as_str);
        Self {
            media_badge: match get("grid_media_badge") {
                Some("icon") => MediaBadge::Icon,
                Some("extension") => MediaBadge::Extension,
                _ => MediaBadge::Off,
            },
            folder_style: match get("folder_preview_style") {
                Some("open") => FolderPreviewStyle::Open,
                _ => FolderPreviewStyle::Classic,
            },
            gallery: get("grid_gallery") == Some("true"),
            density: match get("grid_density") {
                Some("compact") => GridDensity::Compact,
                Some("maximum") => GridDensity::Maximum,
                _ => GridDensity::Normal,
            },
            show_folder_sizes: get("grid_folder_sizes") == Some("true"),
            show_file_sizes: get("grid_file_sizes") == Some("true"),
        }
    }

    pub(crate) fn preferences(self) -> [(&'static str, String); 6] {
        let badge = match self.media_badge {
            MediaBadge::Off => "off",
            MediaBadge::Icon => "icon",
            MediaBadge::Extension => "extension",
        };
        let style = match self.folder_style {
            FolderPreviewStyle::Classic => "classic",
            FolderPreviewStyle::Open => "open",
        };
        let density = match self.density {
            GridDensity::Normal => "normal",
            GridDensity::Compact => "compact",
            GridDensity::Maximum => "maximum",
        };
        [
            ("grid_media_badge", badge.into()),
            ("folder_preview_style", style.into()),
            ("grid_gallery", self.gallery.to_string()),
            ("grid_density", density.into()),
            ("grid_folder_sizes", self.show_folder_sizes.to_string()),
            ("grid_file_sizes", self.show_file_sizes.to_string()),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_unknown_values_keep_the_classic_grid() {
        let defaults = GridPreferences::default();
        let invalid = defaults
            .preferences()
            .map(|(key, _)| (key.to_owned(), "invalid".to_owned()));
        for prefs in [HashMap::new(), HashMap::from(invalid)] {
            let grid = GridPreferences::load(&prefs);
            assert_eq!(grid.media_badge, MediaBadge::Off);
            assert_eq!(grid.folder_style, FolderPreviewStyle::Classic);
            assert_eq!(grid.density, GridDensity::Normal);
            assert!(!grid.gallery);
            assert!(!grid.show_file_sizes && !grid.show_folder_sizes);
        }
    }

    #[test]
    fn grid_choices_round_trip_independently() {
        for media_badge in [MediaBadge::Off, MediaBadge::Icon, MediaBadge::Extension] {
            for density in [
                GridDensity::Normal,
                GridDensity::Compact,
                GridDensity::Maximum,
            ] {
                for (gallery, show_file_sizes) in
                    [(false, false), (false, true), (true, false), (true, true)]
                {
                    let grid = GridPreferences {
                        media_badge,
                        density,
                        gallery,
                        folder_style: FolderPreviewStyle::Open,
                        show_file_sizes,
                        show_folder_sizes: !show_file_sizes,
                    };
                    let prefs = grid
                        .preferences()
                        .map(|(key, value)| (key.to_owned(), value));
                    assert_eq!(GridPreferences::load(&HashMap::from(prefs)), grid);
                }
            }
        }
    }
}
