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
pub enum ThumbnailLayout {
    #[default]
    Normal,
    Compact,
    Gallery,
    Square,
}

impl ThumbnailLayout {
    pub(crate) fn from_preference(value: &str) -> Self {
        match value {
            "compact" => Self::Compact,
            "gallery" => Self::Gallery,
            "square" => Self::Square,
            _ => Self::Normal,
        }
    }

    pub(crate) fn preference_value(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Compact => "compact",
            Self::Gallery => "gallery",
            Self::Square => "square",
        }
    }

    pub(crate) fn spacing(self) -> f32 {
        match self {
            Self::Normal | Self::Square => 8.0,
            Self::Compact => 4.0,
            Self::Gallery => 1.0,
        }
    }

    pub(crate) fn file_margin(self) -> f32 {
        match self {
            Self::Normal | Self::Gallery => 10.0,
            Self::Compact | Self::Square => 6.0,
        }
    }

    /// Fixed space above the captions, independent of the loaded textures.
    pub(crate) fn preview_area_height(self, size: f32) -> f32 {
        if self == Self::Compact {
            // Match the 512 × 346 folder artwork at its Normal display width.
            self.folder_width(size) * (346.0 / 512.0) + self.file_margin()
        } else {
            size
        }
    }

    /// Use the same logical width for layout and preview resolution requests.
    pub fn folder_width(self, size: f32) -> f32 {
        size * 0.85
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GridPreferences {
    pub media_badge: MediaBadge,
    pub folder_style: FolderPreviewStyle,
    pub layout: ThumbnailLayout,
    pub show_folder_sizes: bool,
    pub show_file_sizes: bool,
}

impl GridPreferences {
    pub(crate) fn has_size_row(self) -> bool {
        self.show_file_sizes || self.show_folder_sizes
    }

    pub(crate) fn load(prefs: &HashMap<String, String>) -> Self {
        let get = |key: &str| prefs.get(key).map(String::as_str);
        // Older settings allowed a density and Gallery to be active together.
        let layout = match get("grid_layout") {
            Some(value) => value,
            None if get("grid_gallery") == Some("true") => "gallery",
            None => get("grid_density").unwrap_or("normal"),
        };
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
            layout: ThumbnailLayout::from_preference(layout),
            show_folder_sizes: get("grid_folder_sizes") == Some("true"),
            show_file_sizes: get("grid_file_sizes") == Some("true"),
        }
    }

    pub(crate) fn preferences(self) -> [(&'static str, String); 5] {
        let badge = match self.media_badge {
            MediaBadge::Off => "off",
            MediaBadge::Icon => "icon",
            MediaBadge::Extension => "extension",
        };
        let style = match self.folder_style {
            FolderPreviewStyle::Classic => "classic",
            FolderPreviewStyle::Open => "open",
        };
        [
            ("grid_media_badge", badge.into()),
            ("folder_preview_style", style.into()),
            ("grid_layout", self.layout.preference_value().into()),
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
            assert_eq!(grid.layout, ThumbnailLayout::Normal);
            assert!(!grid.show_file_sizes && !grid.show_folder_sizes);
        }
    }

    #[test]
    fn legacy_gallery_takes_priority_until_a_layout_is_saved() {
        for (density, expected) in [
            ("normal", ThumbnailLayout::Normal),
            ("compact", ThumbnailLayout::Compact),
            ("maximum", ThumbnailLayout::Normal),
        ] {
            let mut prefs = HashMap::from([
                ("grid_gallery".into(), "false".into()),
                ("grid_density".into(), density.into()),
            ]);
            assert_eq!(GridPreferences::load(&prefs).layout, expected);
            prefs.insert("grid_gallery".into(), "true".into());
            assert_eq!(
                GridPreferences::load(&prefs).layout,
                ThumbnailLayout::Gallery
            );
            prefs.insert("grid_layout".into(), density.into());
            assert_eq!(GridPreferences::load(&prefs).layout, expected);
        }
    }

    #[test]
    fn grid_choices_round_trip_independently() {
        for media_badge in [MediaBadge::Off, MediaBadge::Icon, MediaBadge::Extension] {
            for layout in [
                ThumbnailLayout::Normal,
                ThumbnailLayout::Compact,
                ThumbnailLayout::Gallery,
                ThumbnailLayout::Square,
            ] {
                for (show_folder_sizes, show_file_sizes) in
                    [(false, false), (false, true), (true, false), (true, true)]
                {
                    let grid = GridPreferences {
                        media_badge,
                        layout,
                        folder_style: FolderPreviewStyle::Open,
                        show_file_sizes,
                        show_folder_sizes,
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
