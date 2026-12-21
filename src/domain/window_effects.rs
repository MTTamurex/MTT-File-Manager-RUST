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
    /// Zero keeps the selector and slider available, with an opaque window.
    pub(crate) fn active(self) -> bool {
        self.kind != Effect::Off && self.intensity > 0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BackgroundSource {
    #[default]
    System,
    Image,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ImageFit {
    #[default]
    Fill,
    Fit,
    Stretch,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct WindowBackground {
    pub source: BackgroundSource,
    pub path: String,
    pub revision: u64,
    pub fit: ImageFit,
    pub blur: u8,
}

impl WindowBackground {
    /// An edited or restored file can have the same path. Make an explicit
    /// selection visible to viewers that poll the saved appearance.
    pub fn select_image(&mut self, path: String) {
        self.path = path;
        self.revision = self.revision.wrapping_add(1);
    }
}

/// Keep the original top-level kind and intensity. Existing installations
/// without a background entry continue to use the Windows compositor.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct WindowAppearance {
    #[serde(flatten)]
    pub effect: WindowEffects,
    #[serde(default)]
    pub background: WindowBackground,
}

impl WindowAppearance {
    // One atomic preference also keeps an image selection from ever being
    // interpreted as a request for desktop transparency in another process.
    pub const KEY: &'static str = "window_effects";

    pub fn image_active(&self) -> bool {
        self.effect.active() && self.background.source == BackgroundSource::Image
    }

    pub fn from_preference(value: Option<&str>) -> Self {
        value
            .and_then(|s| serde_json::from_str::<Self>(s).ok())
            .filter(|value| value.effect.intensity <= 100 && value.background.blur <= 100)
            .unwrap_or_default()
    }

    pub fn preference(&self) -> (&'static str, String) {
        (
            Self::KEY,
            serde_json::to_string(self).expect("window appearance has only JSON values"),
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
            Some(r#"{"kind":"mica","intensity":80,"background":{"blur":101}}"#),
            Some(r#"{"kind":"mica","intensity":80,"background":{"source":"unknown"}}"#),
        ] {
            assert_eq!(
                WindowAppearance::from_preference(value),
                WindowAppearance::default()
            );
        }
    }

    #[test]
    fn existing_window_effects_keep_the_native_source() {
        let prefs =
            WindowAppearance::from_preference(Some(r#"{"kind":"mica_alt","intensity":78}"#));
        assert_eq!(prefs.effect.kind, Effect::MicaAlt);
        assert_eq!(prefs.effect.intensity, 78);
        assert_eq!(prefs.background, WindowBackground::default());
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
                let prefs = WindowAppearance {
                    effect: WindowEffects { kind, intensity },
                    background: WindowBackground {
                        source: BackgroundSource::Image,
                        path: "image.png".into(),
                        revision: 7,
                        fit: ImageFit::Stretch,
                        blur: 50,
                    },
                };
                let (key, value) = prefs.preference();
                assert_eq!(key, WindowAppearance::KEY);
                assert_eq!(WindowAppearance::from_preference(Some(&value)), prefs);
            }
        }
    }
}
