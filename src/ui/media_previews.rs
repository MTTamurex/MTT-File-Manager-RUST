//! Display switches for file thumbnails and folder previews.
//! While a switch is off nothing of that kind is extracted or shown; stored
//! previews stay until the user clears them in Appearance settings.
use eframe::egui;

pub(crate) const THUMBNAILS_KEY: &str = "show_thumbnails";
pub(crate) const FOLDER_PREVIEWS_KEY: &str = "show_folder_previews";

/// Both switches are on unless the user turned them off.
pub(crate) fn from_preference(value: Option<&str>) -> bool {
    value != Some("false")
}

pub(crate) fn remember(ctx: &egui::Context, thumbnails: bool, folder_previews: bool) {
    ctx.data_mut(|data| {
        data.insert_temp(egui::Id::new(THUMBNAILS_KEY), thumbnails);
        data.insert_temp(egui::Id::new(FOLDER_PREVIEWS_KEY), folder_previews);
    });
    ctx.request_repaint();
}

fn enabled(ctx: &egui::Context, key: &str) -> bool {
    ctx.data(|data| data.get_temp::<bool>(egui::Id::new(key)))
        .unwrap_or(true)
}

pub(crate) fn thumbnails_enabled(ctx: &egui::Context) -> bool {
    enabled(ctx, THUMBNAILS_KEY)
}

pub(crate) fn folder_previews_enabled(ctx: &egui::Context) -> bool {
    enabled(ctx, FOLDER_PREVIEWS_KEY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enabled_by_default_and_switch_independently() {
        let ctx = egui::Context::default();
        assert!(thumbnails_enabled(&ctx));
        assert!(folder_previews_enabled(&ctx));
        remember(&ctx, false, true);
        assert!(!thumbnails_enabled(&ctx));
        assert!(folder_previews_enabled(&ctx));
        remember(&ctx, true, false);
        assert!(thumbnails_enabled(&ctx));
        assert!(!folder_previews_enabled(&ctx));
    }

    #[test]
    fn only_a_saved_false_turns_a_switch_off() {
        assert!(from_preference(None));
        assert!(from_preference(Some("true")));
        assert!(from_preference(Some("garbage")));
        assert!(!from_preference(Some("false")));
    }
}
