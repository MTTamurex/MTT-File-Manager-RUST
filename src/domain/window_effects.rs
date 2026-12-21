//! The window material is independent of the selected colour palette.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Effect {
    #[default]
    Off,
    Transparent,
    Acrylic,
    Mica,
    MicaAlt,
    Glass,
}

impl Effect {
    pub(crate) fn uses_system_backdrop(self) -> bool {
        matches!(self, Self::Acrylic | Self::Mica | Self::MicaAlt)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct WindowEffects {
    pub kind: Effect,
    pub intensity: u8,
}

impl Default for WindowEffects {
    fn default() -> Self {
        Self {
            kind: Effect::Off,
            intensity: 60,
        }
    }
}

impl WindowEffects {
    // A single value keeps viewers from seeing half of a settings change.
    pub const KEY: &'static str = "window_effects";

    /// Zero keeps the selector and slider available, with an opaque window.
    pub(crate) fn active(self) -> bool {
        self.kind != Effect::Off && self.intensity > 0
    }

    pub fn from_preference(value: Option<&str>) -> Self {
        value
            .and_then(|s| serde_json::from_str::<Self>(s).ok())
            .filter(|value| value.intensity <= 100)
            .unwrap_or_default()
    }

    pub fn preference(self) -> (&'static str, String) {
        (
            Self::KEY,
            serde_json::to_string(&self).expect("enum and u8"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_effects_are_opt_in_even_with_invalid_saved_values() {
        for value in [
            None,
            Some(""),
            Some(r#"{"kind":"other","intensity":40}"#),
            Some(r#"{"kind":"glass","intensity":101}"#),
            Some(r#"{"kind":"transparent","intensity":-1}"#),
        ] {
            assert_eq!(
                WindowEffects::from_preference(value),
                WindowEffects::default()
            );
        }
    }

    #[test]
    fn window_effects_keep_intensity_when_switched_off() {
        for kind in [
            Effect::Off,
            Effect::Transparent,
            Effect::Acrylic,
            Effect::Mica,
            Effect::MicaAlt,
            Effect::Glass,
        ] {
            for intensity in [0, 60, 100] {
                let prefs = WindowEffects { kind, intensity };
                let (key, value) = prefs.preference();
                assert_eq!(key, WindowEffects::KEY);
                assert_eq!(WindowEffects::from_preference(Some(&value)), prefs);
            }
        }
    }
}
