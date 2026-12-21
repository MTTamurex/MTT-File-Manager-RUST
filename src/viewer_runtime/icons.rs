//! Icon pack chosen in the file manager, applied to a viewer process so its
//! toolbar icons follow the same pack, line weight and pack areas.

use super::{poll_prefs, theme_poll_remaining, THEME_POLL_INTERVAL};
use crate::domain::icon_area::IconAreas;
use crate::domain::icon_pack::{IconPack, IconStyle, IconWeight};
use eframe::egui;
use std::time::Instant;

const POLL_ID: &str = "saved_icon_style_poll";

fn saved_icon_style() -> Option<(IconStyle, IconAreas)> {
    let [pack, weight, areas] = poll_prefs([
        IconPack::PREFERENCE_KEY,
        IconWeight::PREFERENCE_KEY,
        IconAreas::PREFERENCE_KEY,
    ])?;
    Some(parse(pack.as_deref(), weight.as_deref(), areas.as_deref()))
}

/// Missing preferences fall back to the same defaults as the file manager.
fn parse(pack: Option<&str>, weight: Option<&str>, areas: Option<&str>) -> (IconStyle, IconAreas) {
    let style = IconStyle {
        pack: pack.map(IconPack::from_preference).unwrap_or_default(),
        weight: weight.map(IconWeight::from_preference).unwrap_or_default(),
    };
    let areas = areas.map(IconAreas::from_preference).unwrap_or_default();
    (style, areas)
}

fn apply(ctx: &egui::Context, (style, areas): (IconStyle, IconAreas)) {
    let ui_icons = crate::ui::icon_pack::current(ctx);
    if ui_icons != style || crate::ui::icon_pack::areas(ctx) != areas {
        crate::ui::icon_pack::remember(ctx, style, areas);
        ctx.request_repaint();
    }
}

/// Applies the saved icon pack once, before the first frame is drawn.
pub fn apply_saved_icon_style(ctx: &egui::Context) {
    apply(ctx, saved_icon_style().unwrap_or_default());
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(POLL_ID), Instant::now()));
}

/// Re-reads the icon pack at the theme poll's rate so a change made in the
/// file manager reaches an open viewer. Call every frame.
pub fn poll_saved_icon_style(ctx: &egui::Context) {
    let id = egui::Id::new(POLL_ID);
    let now = Instant::now();
    let last_poll = ctx.data(|data| data.get_temp::<Instant>(id));
    let last_poll = match last_poll {
        Some(last) if now.duration_since(last) < THEME_POLL_INTERVAL => last,
        _ => {
            if let Some(saved) = saved_icon_style() {
                apply(ctx, saved);
            }
            ctx.data_mut(|data| data.insert_temp(id, now));
            now
        }
    };
    ctx.request_repaint_after(theme_poll_remaining(now, last_poll));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::icon_area::IconArea;

    #[test]
    fn missing_preferences_use_the_file_manager_defaults() {
        let (style, areas) = parse(None, None, None);
        assert_eq!(style, IconStyle::default());
        assert_eq!(areas, IconAreas::default());
    }

    #[test]
    fn saved_preferences_round_trip() {
        let mut areas = IconAreas::NONE;
        areas.set(IconArea::Buttons, true);
        let chosen = IconStyle {
            pack: IconPack::Lucide,
            weight: IconWeight::Thin,
        };
        let parsed = parse(
            Some(chosen.pack.preference()),
            Some(chosen.weight.preference()),
            Some(&areas.preference()),
        );
        assert_eq!(parsed, (chosen, areas));
    }

    #[test]
    fn applying_a_saved_style_makes_it_current() {
        let ctx = egui::Context::default();
        let saved = parse(Some(IconPack::Tabler.preference()), None, None);
        apply(&ctx, saved);
        assert_eq!(crate::ui::icon_pack::current(&ctx), saved.0);
        assert_eq!(crate::ui::icon_pack::areas(&ctx), saved.1);
    }
}
