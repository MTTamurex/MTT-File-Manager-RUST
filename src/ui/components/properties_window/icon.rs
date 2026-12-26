//! The item's icon as MTT's lists show it: the icon pack's when one applies,
//! the selected folder artwork for ordinary folders, else the Windows icon.
//! Used inside the window and as the window's own icon (title bar, taskbar).
use crate::app::properties::model::WindowModel;
use crate::domain::file_entry::IconSize;
use crate::domain::folder_appearance::FolderAppearance;
use crate::infrastructure::folder_compose::FolderComposer;
use crate::infrastructure::windows::file_properties::PropertiesTarget;
use crate::ui::icon_pack::{self, PackIcon};
use eframe::egui;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock};

/// Pixels of the window icon; Windows scales it for the title bar and taskbar.
const WINDOW_ICON_SIZE: u32 = 64;

/// Where the item's icon comes from.
#[derive(Clone, Copy, Hash)]
enum Source {
    Pack(PackIcon),
    Folder(FolderAppearance),
    /// The shell icon the loader decodes into `model.icon`.
    Windows,
}

impl Source {
    fn of(ctx: &egui::Context, target: &PropertiesTarget) -> Self {
        let pack = match target {
            PropertiesTarget::File(path) => icon_pack::file_icon(ctx, path, false, IconSize::Jumbo),
            PropertiesTarget::Folder(path) => {
                icon_pack::file_icon(ctx, path, true, IconSize::Jumbo)
            }
            PropertiesTarget::Drive(path) => icon_pack::location_icon(
                ctx,
                crate::domain::icon_area::IconArea::ListPlaces,
                &path.to_string_lossy(),
            ),
            PropertiesTarget::Multi(_) => None,
        };
        if let Some(pack) = pack {
            return Self::Pack(pack);
        }
        match target {
            PropertiesTarget::Folder(path)
                if !crate::ui::icon_loader::uses_native_icon(&path.to_string_lossy(), false) =>
            {
                Self::Folder(crate::ui::folder_appearance::current(ctx))
            }
            _ => Self::Windows,
        }
    }

    fn key(self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut hasher);
        hasher.finish()
    }
}

/// Unpremultiplied RGBA pixels with their size.
struct Pixels {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
}

/// The empty folder artwork in `appearance`, composed once per colour.
fn folder_pixels(appearance: FolderAppearance) -> Option<Arc<Pixels>> {
    static CACHE: OnceLock<Mutex<HashMap<FolderAppearance, Arc<Pixels>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(pixels) = cache.lock().get(&appearance) {
        return Some(pixels.clone());
    }
    let (rgba, width, height) = FolderComposer::try_new()?
        .with_appearance(appearance)
        .compose_empty();
    let pixels = Arc::new(Pixels {
        rgba,
        width,
        height,
    });
    let mut cache = cache.lock();
    if matches!(appearance, FolderAppearance::Custom(_)) {
        cache.retain(|key, _| !matches!(key, FolderAppearance::Custom(_)));
    }
    cache.insert(appearance, pixels.clone());
    Some(pixels)
}

fn windows_pixels(model: &WindowModel) -> Option<Pixels> {
    let icon = model.icon.as_ref()?;
    Some(Pixels {
        rgba: icon.rgba.clone(),
        width: icon.width,
        height: icon.height,
    })
}

pub fn texture(ctx: &egui::Context, model: &mut WindowModel) -> Option<egui::TextureHandle> {
    let source = Source::of(ctx, &model.target);
    if let Source::Pack(icon) = source {
        return icon.texture(ctx);
    }
    let key = source.key();
    if model.texture.as_ref().map(|(cached, _)| *cached) != Some(key) {
        let pixels = match source {
            Source::Folder(appearance) => folder_pixels(appearance)?,
            _ => Arc::new(windows_pixels(model)?),
        };
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [pixels.width as usize, pixels.height as usize],
            &pixels.rgba,
        );
        let texture = ctx.load_texture("properties_icon", image, egui::TextureOptions::LINEAR);
        model.texture = Some((key, texture));
    }
    model.texture.as_ref().map(|(_, texture)| texture.clone())
}

/// The same icon as the window's own; `None` until the Windows icon has
/// loaded, when that is the one shown.
pub fn window_icon(ctx: &egui::Context, model: &mut WindowModel) -> Option<Arc<egui::IconData>> {
    let source = Source::of(ctx, &model.target);
    let key = source.key();
    if model.window_icon.as_ref().map(|(cached, _)| *cached) != Some(key) {
        let rgba = match source {
            Source::Pack(icon) => pack_rgba(icon)?,
            Source::Folder(appearance) => square_rgba(folder_pixels(appearance)?.as_ref())?,
            Source::Windows => square_rgba(&windows_pixels(model)?)?,
        };
        let data = egui::IconData {
            rgba,
            width: WINDOW_ICON_SIZE,
            height: WINDOW_ICON_SIZE,
        };
        model.window_icon = Some((key, Arc::new(data)));
    }
    model.window_icon.as_ref().map(|(_, icon)| icon.clone())
}

fn pack_rgba(icon: PackIcon) -> Option<Vec<u8>> {
    let image = icon.image(WINDOW_ICON_SIZE)?;
    if image.size != [WINDOW_ICON_SIZE as usize; 2] {
        return None;
    }
    Some(
        image
            .pixels
            .iter()
            .flat_map(|pixel| pixel.to_srgba_unmultiplied())
            .collect(),
    )
}

/// Scaled to fit the icon square, centred: the folder artwork is wider than tall.
fn square_rgba(pixels: &Pixels) -> Option<Vec<u8>> {
    let image = image::RgbaImage::from_raw(pixels.width, pixels.height, pixels.rgba.clone())?;
    let scale = WINDOW_ICON_SIZE as f32 / pixels.width.max(pixels.height).max(1) as f32;
    let width = ((pixels.width as f32 * scale).round() as u32).clamp(1, WINDOW_ICON_SIZE);
    let height = ((pixels.height as f32 * scale).round() as u32).clamp(1, WINDOW_ICON_SIZE);
    let scaled = image::imageops::resize(
        &image,
        width,
        height,
        image::imageops::FilterType::CatmullRom,
    );
    let mut square = image::RgbaImage::new(WINDOW_ICON_SIZE, WINDOW_ICON_SIZE);
    image::imageops::overlay(
        &mut square,
        &scaled,
        i64::from((WINDOW_ICON_SIZE - width) / 2),
        i64::from((WINDOW_ICON_SIZE - height) / 2),
    );
    Some(square.into_raw())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_picture_is_centred_in_the_icon_square() {
        let wide = Pixels {
            rgba: [255, 0, 0, 255].repeat(4 * 2),
            width: 4,
            height: 2,
        };
        let rgba = square_rgba(&wide).unwrap();
        let alpha = |x: u32, y: u32| rgba[((y * WINDOW_ICON_SIZE + x) * 4 + 3) as usize];
        assert_eq!(
            rgba.len(),
            (WINDOW_ICON_SIZE * WINDOW_ICON_SIZE * 4) as usize
        );
        assert_eq!(alpha(32, 0), 0, "empty band above");
        assert_eq!(alpha(32, 32), 255, "picture in the middle");
        assert_eq!(alpha(32, 63), 0, "empty band below");
    }
}
