use super::*;
use std::sync::OnceLock;

/// Windows' elevation shield, extracted once and cached per egui context.
pub(crate) fn elevation_shield(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    static PIXELS: OnceLock<Option<(Vec<u8>, u32, u32)>> = OnceLock::new();
    let id = egui::Id::new("elevation_shield");
    if let Some(texture) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(id)) {
        return Some(texture);
    }
    let (rgba, width, height) = PIXELS
        .get_or_init(|| windows::icons::extract_shield_icon().ok())
        .as_ref()?;
    let image = egui::ColorImage::from_rgba_unmultiplied([*width as usize, *height as usize], rgba);
    let texture = ctx.load_texture("elevation_shield", image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
    Some(texture)
}

impl IconLoader {
    /// Ensures the computer icon texture is loaded and returns it.
    ///
    /// Extracts from the Windows Shell once per session. It is not persisted so
    /// theme and shell icon changes are reflected on the next launch.
    /// Used by the item panels, so a pack applies through "Drives and places".
    pub fn ensure_computer_icon(&mut self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        let pack_icon = crate::ui::icon_pack::id_texture(
            ctx,
            crate::domain::icon_area::IconArea::ListPlaces,
            crate::ui::icon_pack::IconId::Computer,
            IconSize::Jumbo,
        );
        if pack_icon.is_some() {
            return pack_icon;
        }
        if self.computer_icon_texture.is_none() {
            if let Ok((data, width, height)) = windows::extract_computer_icon(IconSize::Jumbo) {
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [width as usize, height as usize],
                    &data,
                );
                self.computer_icon_texture =
                    Some(ctx.load_texture("computer_icon", image, egui::TextureOptions::LINEAR));
            }
        }
        self.computer_icon_texture.clone()
    }

    /// Ensures the recycle bin icon texture is loaded and returns it.
    ///
    /// Extracts from the Windows Shell once per session and does not persist it.
    pub fn ensure_recycle_bin_icon(
        &mut self,
        ctx: &egui::Context,
        area: crate::domain::icon_area::IconArea,
    ) -> Option<egui::TextureHandle> {
        let pack_icon = crate::ui::icon_pack::id_texture(
            ctx,
            area,
            crate::ui::icon_pack::IconId::RecycleBin,
            IconSize::Jumbo,
        );
        if pack_icon.is_some() {
            return pack_icon;
        }
        if let Some(tex) = &self.recycle_bin_icon_texture {
            return Some(tex.clone());
        }

        if let Ok((data, width, height)) = windows::extract_recycle_bin_icon(IconSize::Jumbo) {
            let image =
                egui::ColorImage::from_rgba_unmultiplied([width as usize, height as usize], &data);
            let texture = ctx.load_texture("recycle_bin_icon", image, egui::TextureOptions::LINEAR);
            self.recycle_bin_icon_texture = Some(texture.clone());
            return Some(texture);
        }

        None
    }
}
