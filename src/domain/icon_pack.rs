/// User-selected icon set. `Windows` keeps the shell icons and the default SVGs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum IconPack {
    #[default]
    Windows,
    Lucide,
    Phosphor,
    Fluent,
    Tabler,
    Solar,
}

impl IconPack {
    pub const PREFERENCE_KEY: &'static str = "icon_pack";
    pub const ALL: [Self; 6] = [
        Self::Windows,
        Self::Lucide,
        Self::Phosphor,
        Self::Fluent,
        Self::Tabler,
        Self::Solar,
    ];

    pub fn from_preference(value: &str) -> Self {
        match value {
            "lucide" => Self::Lucide,
            "phosphor" => Self::Phosphor,
            "fluent" => Self::Fluent,
            "tabler" => Self::Tabler,
            "solar" => Self::Solar,
            _ => Self::Windows,
        }
    }

    pub fn preference(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Lucide => "lucide",
            Self::Phosphor => "phosphor",
            Self::Fluent => "fluent",
            Self::Tabler => "tabler",
            Self::Solar => "solar",
        }
    }

    /// True for the third-party packs that replace shell icons.
    pub fn is_custom(self) -> bool {
        self != Self::Windows
    }

    /// Weights the pack can draw. Fluent has no complete thin style upstream.
    pub fn weights(self) -> &'static [IconWeight] {
        match self {
            Self::Fluent => &[IconWeight::Medium, IconWeight::Regular],
            _ => &IconWeight::ALL,
        }
    }

    /// The weight actually drawn for `weight`: one the pack lacks becomes Medium.
    pub fn drawn_weight(self, weight: IconWeight) -> IconWeight {
        if self.weights().contains(&weight) {
            weight
        } else {
            IconWeight::Medium
        }
    }
}

/// Line weight of the third-party packs. Stroke packs (Lucide, Tabler, Solar) change
/// their stroke width; filled packs switch to a lighter upstream variant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum IconWeight {
    Thin,
    #[default]
    Medium,
    Regular,
}

impl IconWeight {
    pub const PREFERENCE_KEY: &'static str = "icon_weight";
    pub const ALL: [Self; 3] = [Self::Thin, Self::Medium, Self::Regular];

    pub fn from_preference(value: &str) -> Self {
        match value {
            "thin" => Self::Thin,
            "regular" => Self::Regular,
            _ => Self::Medium,
        }
    }

    pub fn preference(self) -> &'static str {
        match self {
            Self::Thin => "thin",
            Self::Medium => "medium",
            Self::Regular => "regular",
        }
    }
}

/// Pack and line weight used to draw icons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct IconStyle {
    pub pack: IconPack,
    pub weight: IconWeight,
}

impl IconStyle {
    pub fn is_custom(self) -> bool {
        self.pack.is_custom()
    }

    /// The style actually drawn: Windows ignores the weight, and a weight the
    /// pack lacks becomes the one it draws instead.
    pub fn drawn(self) -> Self {
        if self.is_custom() {
            Self {
                pack: self.pack,
                weight: self.pack.drawn_weight(self.weight),
            }
        } else {
            Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_round_trip_and_default_to_windows() {
        for pack in IconPack::ALL {
            assert_eq!(IconPack::from_preference(pack.preference()), pack);
        }
        assert_eq!(IconPack::from_preference("unknown"), IconPack::Windows);
        assert_eq!(IconPack::default(), IconPack::Windows);
        assert!(!IconPack::Windows.is_custom());
        assert!(IconPack::Lucide.is_custom());
    }

    #[test]
    fn weights_round_trip_and_default_to_medium() {
        for weight in IconWeight::ALL {
            assert_eq!(IconWeight::from_preference(weight.preference()), weight);
        }
        assert_eq!(IconWeight::from_preference("unknown"), IconWeight::Medium);
        assert_eq!(IconWeight::default(), IconWeight::Medium);
    }

    #[test]
    fn drawn_style_shares_one_key_for_identical_artwork() {
        let style = |pack, weight| IconStyle { pack, weight };
        assert_eq!(
            style(IconPack::Fluent, IconWeight::Thin).drawn(),
            style(IconPack::Fluent, IconWeight::Medium)
        );
        assert_eq!(
            style(IconPack::Windows, IconWeight::Thin).drawn(),
            IconStyle::default()
        );
        assert_eq!(
            style(IconPack::Lucide, IconWeight::Thin).drawn(),
            style(IconPack::Lucide, IconWeight::Thin)
        );
    }

    #[test]
    fn fluent_offers_no_thin_weight_and_draws_it_as_medium() {
        assert!(!IconPack::Fluent.weights().contains(&IconWeight::Thin));
        assert_eq!(
            IconPack::Fluent.drawn_weight(IconWeight::Thin),
            IconWeight::Medium
        );
        for pack in [
            IconPack::Lucide,
            IconPack::Phosphor,
            IconPack::Tabler,
            IconPack::Solar,
        ] {
            assert_eq!(pack.weights(), &IconWeight::ALL);
            assert_eq!(pack.drawn_weight(IconWeight::Thin), IconWeight::Thin);
        }
    }
}
