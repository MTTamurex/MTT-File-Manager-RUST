use super::*;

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
