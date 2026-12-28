//! Rasterised pack icons, cached per (style, icon, pixel size, colour).

use super::{file_kind, places, style_in, theme_icon_color, IconId};
use crate::domain::file_entry::IconSize;
use crate::domain::icon_area::IconArea;
use crate::domain::icon_pack::IconStyle;
use eframe::egui::{self, TextureFilter, TextureHandle, TextureOptions};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;

const CACHE_ID: &str = "icon_pack_textures";
/// Folder artwork is one texture drawn at every size, so it uses the largest raster.
const FOLDER_SIZE: IconSize = IconSize::Jumbo;

#[derive(Default)]
struct PackTextures {
    by_key: HashMap<u64, TextureHandle>,
    folder_key: Option<u64>,
}

type SharedTextures = Arc<Mutex<PackTextures>>;

fn cache(ctx: &egui::Context) -> SharedTextures {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<SharedTextures>(egui::Id::new(CACHE_ID))
            .clone()
    })
}

pub(super) fn clear(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove_temp::<SharedTextures>(egui::Id::new(CACHE_ID)));
}

fn pixels(size: IconSize) -> u32 {
    match size {
        IconSize::Small => 32,
        IconSize::Large => 64,
        IconSize::Jumbo => 256,
    }
}

/// Pack icon `name` rasterised at `px` physical pixels in `color`.
pub(super) fn named_texture(
    ctx: &egui::Context,
    style: IconStyle,
    name: &str,
    px: u32,
    color: [u8; 4],
) -> Option<TextureHandle> {
    let key = {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (style, name, px, color).hash(&mut hasher);
        hasher.finish()
    };
    let cache = cache(ctx);
    if let Some(texture) = cache.lock().by_key.get(&key) {
        return Some(texture.clone());
    }
    let svg = crate::embedded_assets::icon_svg(style, name)?;
    let image = crate::ui::svg_icons::render_svg_to_image(&svg, px, color, 1.0, false)?;
    let options = TextureOptions {
        mipmap_mode: Some(TextureFilter::Linear),
        ..TextureOptions::LINEAR
    };
    let texture = ctx.load_texture(
        format!(
            "icon_pack_{}_{}_{name}_{px}",
            style.pack.preference(),
            style.weight.preference()
        ),
        image,
        options,
    );
    let mut cache = cache.lock();
    // Folder colours are arbitrary. Keep only the active full-size texture.
    if name == IconId::Folder.name() && px == pixels(FOLDER_SIZE) {
        if let Some(previous) = cache.folder_key.replace(key) {
            cache.by_key.remove(&previous);
        }
    }
    cache.by_key.insert(key, texture.clone());
    Some(texture)
}

/// A pack icon to draw: which artwork, at what size, in which colour.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PackIcon {
    style: IconStyle,
    name: &'static str,
    px: u32,
    color: [u8; 4],
}

impl PackIcon {
    pub(crate) fn texture(self, ctx: &egui::Context) -> Option<TextureHandle> {
        named_texture(ctx, self.style, self.name, self.px, self.color)
    }

    /// The icon rasterised at `px` pixels, for use outside egui (a window icon).
    pub(crate) fn image(self, px: u32) -> Option<egui::ColorImage> {
        let svg = crate::embedded_assets::icon_svg(self.style, self.name)?;
        crate::ui::svg_icons::render_svg_to_image(&svg, px, self.color, 1.0, false)
    }
}

/// Item areas list drives and other places among their folders; those follow
/// "Drives and places" instead.
fn resolve_area(area: IconArea, id: IconId) -> IconArea {
    if id.is_place() && matches!(area, IconArea::Files | IconArea::Folders) {
        IconArea::ListPlaces
    } else {
        area
    }
}

/// Pack icon in the theme colour; `None` with the Windows pack or when `area` is off.
fn id_icon(ctx: &egui::Context, area: IconArea, id: IconId, size: IconSize) -> Option<PackIcon> {
    let area = resolve_area(area, id);
    if id == IconId::Folder {
        return folder_icon(ctx, area);
    }
    let style = style_in(ctx, area);
    if !style.is_custom() {
        return None;
    }
    Some(PackIcon {
        style,
        name: id.name(),
        px: pixels(size),
        color: theme_icon_color(ctx),
    })
}

pub(crate) fn id_texture(
    ctx: &egui::Context,
    area: IconArea,
    id: IconId,
    size: IconSize,
) -> Option<TextureHandle> {
    id_icon(ctx, area, id, size)?.texture(ctx)
}

/// Folder icon in the folder colour (theme colour for "Original"); `None` with
/// the Windows pack or when `area` is off.
fn folder_icon(ctx: &egui::Context, area: IconArea) -> Option<PackIcon> {
    let style = style_in(ctx, area);
    if !style.is_custom() {
        return None;
    }
    let color = crate::ui::folder_appearance::current(ctx)
        .color()
        .map(|[r, g, b]| [r, g, b, 255])
        .unwrap_or_else(|| theme_icon_color(ctx));
    Some(PackIcon {
        style,
        name: IconId::Folder.name(),
        px: pixels(FOLDER_SIZE),
        color,
    })
}

pub(crate) fn folder_texture(ctx: &egui::Context, area: IconArea) -> Option<TextureHandle> {
    folder_icon(ctx, area)?.texture(ctx)
}

/// Pack icon for a file or folder shown as a list item; `None` with the
/// Windows pack or when that kind of item is switched off.
pub(crate) fn file_icon(
    ctx: &egui::Context,
    path: &Path,
    is_folder: bool,
    size: IconSize,
) -> Option<PackIcon> {
    if is_folder {
        let id = places::location_icon(&path.to_string_lossy());
        id_icon(ctx, IconArea::Folders, id, size)
    } else {
        id_icon(ctx, IconArea::Files, file_kind::file_icon(ctx, path), size)
    }
}

pub(crate) fn file_texture(
    ctx: &egui::Context,
    path: &Path,
    is_folder: bool,
    size: IconSize,
) -> Option<TextureHandle> {
    file_icon(ctx, path, is_folder, size)?.texture(ctx)
}

/// Pack icon for a drive, network root or folder location shown in `area`.
pub(crate) fn location_icon(ctx: &egui::Context, area: IconArea, path: &str) -> Option<PackIcon> {
    id_icon(ctx, area, places::location_icon(path), IconSize::Jumbo)
}

pub(crate) fn location_texture(
    ctx: &egui::Context,
    area: IconArea,
    path: &str,
) -> Option<TextureHandle> {
    location_icon(ctx, area, path)?.texture(ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::folder_appearance::FolderAppearance;
    use crate::domain::icon_area::IconAreas;
    use crate::domain::icon_pack::IconPack;
    use crate::ui::folder_appearance;

    #[test]
    fn custom_folder_colors_update_pack_and_preview_without_accumulating_textures() {
        let ctx = egui::Context::default();
        let style = IconStyle {
            pack: IconPack::Lucide,
            ..Default::default()
        };
        super::super::remember(&ctx, style, IconAreas::from_preference("folders"));
        let folder = |rgb: [u8; 3]| {
            folder_appearance::remember(&ctx, FolderAppearance::Custom(rgb));
            let icon = folder_icon(&ctx, IconArea::Folders).unwrap();
            let [r, g, b] = rgb;
            assert_eq!(icon.color, [r, g, b, 255]);
            let composer = folder_appearance::artwork(&ctx).composer.unwrap();
            let texture = icon.texture(&ctx).unwrap();
            (texture, composer.compose_empty_for_size(128).0)
        };
        let (first_icon, first_preview) = folder([210, 50, 90]);
        let (second_icon, second_preview) = folder([10, 170, 90]);
        assert_ne!(first_icon.id(), second_icon.id());
        assert_ne!(first_preview, second_preview);
        assert_eq!(cache(&ctx).lock().by_key.len(), 1);
    }
}
