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

#[derive(Clone, Default)]
struct PackTextures(Arc<Mutex<HashMap<u64, TextureHandle>>>);

fn cache(ctx: &egui::Context) -> PackTextures {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<PackTextures>(egui::Id::new(CACHE_ID))
            .clone()
    })
}

pub(super) fn clear(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove_temp::<PackTextures>(egui::Id::new(CACHE_ID)));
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
    if let Some(texture) = cache.0.lock().get(&key) {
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
    cache.0.lock().insert(key, texture.clone());
    Some(texture)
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
pub(crate) fn id_texture(
    ctx: &egui::Context,
    area: IconArea,
    id: IconId,
    size: IconSize,
) -> Option<TextureHandle> {
    let area = resolve_area(area, id);
    if id == IconId::Folder {
        return folder_texture(ctx, area);
    }
    let style = style_in(ctx, area);
    if !style.is_custom() {
        return None;
    }
    named_texture(ctx, style, id.name(), pixels(size), theme_icon_color(ctx))
}

/// Folder icon in the folder colour (theme colour for "Original"); `None` with
/// the Windows pack or when `area` is off.
pub(crate) fn folder_texture(ctx: &egui::Context, area: IconArea) -> Option<TextureHandle> {
    let style = style_in(ctx, area);
    if !style.is_custom() {
        return None;
    }
    let color = crate::ui::folder_appearance::current(ctx)
        .color()
        .map(|[r, g, b]| [r, g, b, 255])
        .unwrap_or_else(|| theme_icon_color(ctx));
    named_texture(
        ctx,
        style,
        IconId::Folder.name(),
        pixels(FOLDER_SIZE),
        color,
    )
}

/// Pack icon for a file or folder shown as a list item; `None` with the
/// Windows pack or when that kind of item is switched off.
pub(crate) fn file_texture(
    ctx: &egui::Context,
    path: &Path,
    is_folder: bool,
    size: IconSize,
) -> Option<TextureHandle> {
    if is_folder {
        let id = places::location_icon(&path.to_string_lossy());
        id_texture(ctx, IconArea::Folders, id, size)
    } else {
        id_texture(ctx, IconArea::Files, file_kind::file_icon(path), size)
    }
}

/// Pack icon for a drive, network root or folder location shown in `area`.
pub(crate) fn location_texture(
    ctx: &egui::Context,
    area: IconArea,
    path: &str,
) -> Option<TextureHandle> {
    id_texture(ctx, area, places::location_icon(path), IconSize::Jumbo)
}
