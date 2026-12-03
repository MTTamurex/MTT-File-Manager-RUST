//! Optional "keep the main window above other windows".
use eframe::egui;

pub(crate) const PREFERENCE_KEY: &str = "always_on_top";

pub(crate) fn from_preference(value: Option<&str>) -> bool {
    value == Some("true")
}

/// Applies the preference to the main window, also from a child viewport.
pub(crate) fn apply(ctx: &egui::Context, enabled: bool) {
    let level = if enabled {
        egui::WindowLevel::AlwaysOnTop
    } else {
        egui::WindowLevel::Normal
    };
    ctx.send_viewport_cmd_to(
        egui::ViewportId::ROOT,
        egui::ViewportCommand::WindowLevel(level),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preference_defaults_to_off() {
        assert!(!from_preference(None));
        assert!(!from_preference(Some("false")));
        assert!(from_preference(Some("true")));
    }
}
