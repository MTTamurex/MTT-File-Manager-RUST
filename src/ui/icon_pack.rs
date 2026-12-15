//! Selected icon pack: Windows shell icons or an embedded third-party pack.
//!
//! The choice lives in `ctx.data` (like the folder appearance) so renderers and
//! icon loaders can read it without access to the app state.

mod apply;
mod file_kind;
mod glyph;
mod icon_id;
mod places;
mod textures;

pub(crate) use glyph::{paint_badge_glyph, paint_glyph, paint_named};
pub(crate) use icon_id::IconId;
pub(crate) use textures::{
    file_icon, file_texture, folder_texture, id_texture, location_icon, location_texture, PackIcon,
};

use crate::domain::icon_area::{IconArea, IconAreas};
use crate::domain::icon_pack::{IconPack, IconStyle, IconWeight};
use eframe::egui;
use std::sync::atomic::{AtomicU8, Ordering};

const STYLE_ID: &str = "icon_style";

/// Copy of the tray's style for native (non-egui) menus.
static NATIVE_MENU_STYLE: AtomicU8 = AtomicU8::new(0);

/// The selected pack and weight, whatever areas use them.
pub(crate) fn current(ctx: &egui::Context) -> IconStyle {
    ctx.data(|data| data.get_temp(egui::Id::new(STYLE_ID)))
        .unwrap_or_default()
}

/// Areas of the app that use the selected pack.
pub(crate) fn areas(ctx: &egui::Context) -> IconAreas {
    ctx.data(|data| data.get_temp(egui::Id::new(IconAreas::PREFERENCE_KEY)))
        .unwrap_or_default()
}

/// Style that `area` draws with: the selected one, or Windows when the area is off.
pub(crate) fn style_in(ctx: &egui::Context, area: IconArea) -> IconStyle {
    style_for(current(ctx), areas(ctx), area)
}

/// Normalised (see [`IconStyle::drawn`]) so equal artwork shares cache keys.
fn style_for(style: IconStyle, areas: IconAreas, area: IconArea) -> IconStyle {
    if areas.contains(area) {
        style.drawn()
    } else {
        IconStyle::default()
    }
}

pub(crate) fn remember(ctx: &egui::Context, style: IconStyle, areas: IconAreas) {
    if current(ctx) != style {
        textures::clear(ctx);
    }
    ctx.data_mut(|data| {
        data.insert_temp(egui::Id::new(STYLE_ID), style);
        data.insert_temp(egui::Id::new(IconAreas::PREFERENCE_KEY), areas);
    });
    let tray = style_for(style, areas, IconArea::Tray);
    NATIVE_MENU_STYLE.store(style_index(tray), Ordering::Relaxed);
}

pub(crate) fn native_menu_style() -> IconStyle {
    style_from_index(NATIVE_MENU_STYLE.load(Ordering::Relaxed))
}

/// Pack in the low nibble, weight in the high nibble.
fn style_index(style: IconStyle) -> u8 {
    let pack = IconPack::ALL.iter().position(|p| *p == style.pack);
    let weight = IconWeight::ALL.iter().position(|w| *w == style.weight);
    pack.unwrap_or(0) as u8 | (weight.unwrap_or(0) as u8) << 4
}

fn style_from_index(index: u8) -> IconStyle {
    IconStyle {
        pack: IconPack::ALL
            .get(usize::from(index & 0x0f))
            .copied()
            .unwrap_or_default(),
        weight: IconWeight::ALL
            .get(usize::from(index >> 4))
            .copied()
            .unwrap_or_default(),
    }
}

/// Monochrome icon colour for the current light/dark theme.
pub(crate) fn theme_icon_color(ctx: &egui::Context) -> [u8; 4] {
    if ctx.global_style().visuals.dark_mode {
        [220, 220, 220, 255]
    } else {
        [60, 60, 60, 255]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::navigation_state::ThemeMode;
    use crate::domain::file_entry::IconSize;

    fn style(pack: IconPack) -> IconStyle {
        IconStyle {
            pack,
            weight: IconWeight::default(),
        }
    }

    #[test]
    fn style_choice_survives_theme_changes() {
        let ctx = egui::Context::default();
        assert_eq!(current(&ctx), IconStyle::default());
        for pack in IconPack::ALL {
            for weight in IconWeight::ALL {
                let chosen = IconStyle { pack, weight };
                remember(&ctx, chosen, IconAreas::ALL);
                for theme in [ThemeMode::Light, ThemeMode::Dark] {
                    crate::ui::theme::apply_theme_visuals(&ctx, theme);
                    assert_eq!(current(&ctx), chosen);
                }
            }
        }
    }

    #[test]
    fn native_menu_index_round_trips() {
        for pack in IconPack::ALL {
            for weight in IconWeight::ALL {
                let chosen = IconStyle { pack, weight };
                assert_eq!(style_from_index(style_index(chosen)), chosen);
            }
        }
        assert_eq!(style_from_index(u8::MAX), IconStyle::default());
    }

    #[test]
    fn changing_the_weight_redraws_pack_textures() {
        let ctx = egui::Context::default();
        remember(&ctx, style(IconPack::Lucide), IconAreas::ALL);
        let medium = id_texture(
            &ctx,
            IconArea::ListPlaces,
            IconId::Computer,
            IconSize::Large,
        )
        .unwrap();
        remember(
            &ctx,
            IconStyle {
                pack: IconPack::Lucide,
                weight: IconWeight::Thin,
            },
            IconAreas::ALL,
        );
        let thin = id_texture(
            &ctx,
            IconArea::ListPlaces,
            IconId::Computer,
            IconSize::Large,
        )
        .unwrap();
        assert_ne!(medium.id(), thin.id());
    }

    #[test]
    fn windows_pack_draws_no_pack_textures() {
        let ctx = egui::Context::default();
        remember(&ctx, style(IconPack::Windows), IconAreas::ALL);
        assert!(id_texture(
            &ctx,
            IconArea::ListPlaces,
            IconId::Computer,
            IconSize::Large
        )
        .is_none());
        assert!(folder_texture(&ctx, IconArea::Folders).is_none());
        remember(&ctx, style(IconPack::Lucide), IconAreas::ALL);
        assert!(id_texture(
            &ctx,
            IconArea::ListPlaces,
            IconId::Computer,
            IconSize::Large
        )
        .is_some());
        assert!(folder_texture(&ctx, IconArea::Folders).is_some());
        remember(&ctx, style(IconPack::Windows), IconAreas::ALL);
    }

    #[test]
    fn areas_switched_off_fall_back_to_windows() {
        let ctx = egui::Context::default();
        let file = std::path::Path::new(r"C:\Folder\notes.txt");
        let folder = std::path::Path::new(r"C:\Folder");
        for off in IconArea::ALL {
            let mut areas = IconAreas::ALL;
            areas.set(off, false);
            remember(&ctx, style(IconPack::Lucide), areas);
            for area in IconArea::ALL {
                assert_eq!(style_in(&ctx, area).is_custom(), area != off, "{off:?}");
            }
            assert_eq!(
                file_texture(&ctx, file, false, IconSize::Large).is_none(),
                off == IconArea::Files
            );
            assert_eq!(
                file_texture(&ctx, folder, true, IconSize::Large).is_none(),
                off == IconArea::Folders
            );
            // A network root listed among folders is a place.
            assert_eq!(
                location_texture(&ctx, IconArea::Folders, r"\\server\share").is_none(),
                off == IconArea::ListPlaces
            );
            // The tray reads a process-wide copy, so test its pure mapping.
            let tray = style_for(style(IconPack::Lucide), areas, IconArea::Tray);
            assert_eq!(tray.is_custom(), off != IconArea::Tray);
        }
        remember(&ctx, IconStyle::default(), IconAreas::ALL);
    }

    #[test]
    fn every_icon_id_exists_in_every_pack() {
        let names = crate::embedded_assets::icon_packs::NAMES;
        for id in IconId::ALL {
            assert!(names.contains(&id.name()), "{id:?}");
        }
    }

    #[test]
    fn every_pack_icon_renders_at_small_and_large_sizes() {
        for pack in IconPack::ALL.into_iter().filter(|p| p.is_custom()) {
            for weight in IconWeight::ALL {
                let chosen = IconStyle { pack, weight };
                for name in crate::embedded_assets::icon_packs::NAMES {
                    let svg = crate::embedded_assets::icon_packs::svg(chosen, name)
                        .unwrap_or_else(|| panic!("{chosen:?} {name}"));
                    for px in [16, 256] {
                        let image = crate::ui::svg_icons::render_svg_to_image(
                            &svg,
                            px,
                            [60, 60, 60, 255],
                            1.0,
                            false,
                        )
                        .unwrap_or_else(|| panic!("{chosen:?} {name} {px}"));
                        assert!(
                            image.pixels.iter().any(|p| p.a() > 0),
                            "{chosen:?} {name} {px}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn windows_pack_keeps_default_svgs_and_packs_replace_them() {
        let default_svg = crate::embedded_assets::get_icon("settings");
        assert_eq!(
            crate::embedded_assets::icon_svg(style(IconPack::Windows), "settings").as_deref(),
            default_svg
        );
        assert_ne!(
            crate::embedded_assets::icon_svg(style(IconPack::Phosphor), "settings").as_deref(),
            default_svg
        );
    }

    #[test]
    fn command_palette_icon_ignores_the_chosen_pack() {
        let fixed = crate::embedded_assets::get_icon("command").expect("command icon");
        for pack in IconPack::ALL {
            for weight in IconWeight::ALL {
                let chosen = IconStyle { pack, weight };
                assert_eq!(
                    crate::embedded_assets::icon_svg(chosen, "command").as_deref(),
                    Some(fixed),
                    "{chosen:?}"
                );
            }
        }
        let image =
            crate::ui::svg_icons::render_svg_to_image(fixed, 16, [60, 60, 60, 255], 1.0, false)
                .expect("command icon renders");
        assert!(image.pixels.iter().any(|p| p.a() > 0));
    }
}
