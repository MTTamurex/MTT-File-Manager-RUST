#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FolderPreviewStyle {
    #[default]
    Classic,
    Open,
}

/// Color and style must travel together through composition and both preview caches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FolderPreviewVariant {
    pub color: FolderAppearance,
    pub style: FolderPreviewStyle,
}

impl From<FolderAppearance> for FolderPreviewVariant {
    fn from(color: FolderAppearance) -> Self {
        Self {
            color,
            style: FolderPreviewStyle::Classic,
        }
    }
}

impl FolderPreviewVariant {
    pub(crate) const OPEN_CUSTOM_BASE: i64 = 1 << 62;

    pub(crate) fn cache_version(self, format: i64) -> i64 {
        let version = match self.style {
            FolderPreviewStyle::Classic => return self.color.cache_version(format),
            // Recompose only Open with the clean back and vertically centered cover.
            FolderPreviewStyle::Open => self.color.cache_version(format + 2),
        };
        if version < 0 {
            Self::OPEN_CUSTOM_BASE | (version & i64::MAX)
        } else {
            (1 << 61) | version
        }
    }
}

/// User-selected folder artwork, independent of the interface theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FolderAppearance {
    #[default]
    Original,
    PastelYellow,
    BlueGray,
    DarkSlateBlue,
    Lavender,
    Custom([u8; 3]),
}

impl FolderAppearance {
    pub const PREFERENCE_KEY: &'static str = "folder_appearance";
    /// One entry per settings option, with the initial picker colour for Custom.
    pub const ALL: [Self; 6] = [
        Self::Original,
        Self::PastelYellow,
        Self::BlueGray,
        Self::DarkSlateBlue,
        Self::Lavender,
        Self::Custom([0xFF, 0xD2, 0x4B]),
    ];

    pub fn from_preference(value: &str) -> Self {
        match value {
            "soft" | "pastel_yellow" => Self::PastelYellow,
            "blue_gray" => Self::BlueGray,
            "sage_green" | "dark_slate_blue" => Self::DarkSlateBlue,
            "lavender" => Self::Lavender,
            _ => Self::parse_custom(value).unwrap_or_default(),
        }
    }

    fn parse_custom(value: &str) -> Option<Self> {
        let hex = value.strip_prefix('#')?;
        if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
        Some(Self::Custom([r, g, b]))
    }

    pub fn preference(self) -> String {
        let name = match self {
            Self::Original => "original",
            Self::PastelYellow => "pastel_yellow",
            Self::BlueGray => "blue_gray",
            Self::DarkSlateBlue => "dark_slate_blue",
            Self::Lavender => "lavender",
            Self::Custom([r, g, b]) => return format!("#{r:02X}{g:02X}{b:02X}"),
        };
        name.to_owned()
    }

    pub fn color(self) -> Option<[u8; 3]> {
        match self {
            Self::Original => None,
            Self::PastelYellow => Some([0xE8, 0xD8, 0x8A]),
            Self::BlueGray => Some([0x8F, 0xAF, 0xC4]),
            Self::DarkSlateBlue => Some([0x46, 0x5D, 0x70]),
            Self::Lavender => Some([0xB5, 0xA6, 0xCB]),
            Self::Custom(rgb) => Some(rgb),
        }
    }

    pub fn cache_version(self, original_version: i64) -> i64 {
        // Keep existing Original cache entries valid while separating the artwork variants.
        match self {
            Self::Original => original_version,
            // The former darkened Soft variant used namespace 1_000_000.
            Self::PastelYellow => original_version + 2_000_000,
            Self::BlueGray => original_version + 3_000_000,
            Self::DarkSlateBlue => original_version + 7_000_000,
            Self::Lavender => original_version + 5_000_000,
            // Negative versions share one custom slot per folder. The low 24 bits
            // identify the exact colour, even when the source image is unchanged.
            Self::Custom([r, g, b]) => {
                i64::MIN | (original_version << 24) | i64::from(u32::from_be_bytes([0, r, g, b]))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_round_trip_and_default_to_original() {
        for appearance in FolderAppearance::ALL {
            assert_eq!(
                FolderAppearance::from_preference(&appearance.preference()),
                appearance
            );
        }
        assert_eq!(
            FolderAppearance::from_preference("unknown"),
            FolderAppearance::Original
        );
        assert_ne!(
            FolderAppearance::Original.cache_version(2),
            FolderAppearance::PastelYellow.cache_version(2)
        );
        assert_eq!(
            FolderAppearance::from_preference("soft"),
            FolderAppearance::PastelYellow
        );
        let versions: std::collections::HashSet<_> = FolderAppearance::ALL
            .into_iter()
            .map(|a| a.cache_version(2))
            .collect();
        assert_eq!(versions.len(), FolderAppearance::ALL.len());
        assert!(!versions.contains(&1_000_002));
        assert!(!versions.contains(&4_000_002));
        assert!(!versions.contains(&6_000_002));
        assert_eq!(
            FolderAppearance::DarkSlateBlue.color(),
            Some([0x46, 0x5D, 0x70])
        );
        assert_eq!(
            FolderAppearance::from_preference("sage_green"),
            FolderAppearance::DarkSlateBlue
        );
    }

    #[test]
    fn custom_colours_round_trip_and_reject_invalid_rgb() {
        let appearance = FolderAppearance::from_preference("#00aF09");
        assert_eq!(appearance, FolderAppearance::Custom([0, 175, 9]));
        assert_eq!(appearance.color(), Some([0, 175, 9]));
        assert_eq!(appearance.preference(), "#00AF09");
        for invalid in [
            "#abc",
            "#12345678",
            "#+12345",
            "#00é00",
            "00AF09",
            "#ZZ0000",
        ] {
            assert_eq!(
                FolderAppearance::from_preference(invalid),
                FolderAppearance::Original
            );
        }
    }

    #[test]
    fn centered_cover_replaces_only_the_open_artwork_in_the_cache() {
        for color in FolderAppearance::ALL {
            let classic = color.cache_version(4);
            let open = FolderPreviewVariant {
                color,
                style: FolderPreviewStyle::Open,
            };
            assert_eq!(FolderPreviewVariant::from(color).cache_version(4), classic);
            for previous in [classic, color.cache_version(5)] {
                let old_open = if previous < 0 {
                    FolderPreviewVariant::OPEN_CUSTOM_BASE | (previous & i64::MAX)
                } else {
                    (1 << 61) | previous
                };
                assert_ne!(open.cache_version(4), old_open);
            }
        }
    }

    #[test]
    fn custom_cache_versions_distinguish_colour_and_format() {
        let mut versions = std::collections::HashSet::new();
        for rgb in [[0; 3], [1, 0, 0], [0, 1, 0], [0, 0, 1], [255; 3]] {
            for format in [3, 4] {
                let version = FolderAppearance::Custom(rgb).cache_version(format);
                assert!(version < 0);
                assert!(versions.insert(version));
            }
        }
    }
}
