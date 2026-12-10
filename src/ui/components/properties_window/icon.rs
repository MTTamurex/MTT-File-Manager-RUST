//! Turns the decoded shell icon into a texture, once, on the UI thread.
//! A third-party icon pack replaces it for files, folders and drives.
use crate::app::properties::model::WindowModel;
use crate::domain::file_entry::IconSize;
use crate::infrastructure::windows::file_properties::PropertiesTarget;
use crate::ui::icon_pack;
use eframe::egui;

fn pack_texture(ctx: &egui::Context, target: &PropertiesTarget) -> Option<egui::TextureHandle> {
    match target {
        PropertiesTarget::File(path) => icon_pack::file_texture(ctx, path, false, IconSize::Jumbo),
        PropertiesTarget::Folder(path) => icon_pack::file_texture(ctx, path, true, IconSize::Jumbo),
        PropertiesTarget::Drive(path) => icon_pack::location_texture(
            ctx,
            crate::domain::icon_area::IconArea::ListPlaces,
            &path.to_string_lossy(),
        ),
        PropertiesTarget::Multi(_) => None,
    }
}

pub fn texture(ctx: &egui::Context, model: &mut WindowModel) -> Option<egui::TextureHandle> {
    if let Some(texture) = pack_texture(ctx, &model.target) {
        return Some(texture);
    }
    if model.texture.is_none() {
        let icon = model.icon.as_ref()?;
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [icon.width as usize, icon.height as usize],
            &icon.rgba,
        );
        model.texture =
            Some(ctx.load_texture("properties_icon", image, egui::TextureOptions::LINEAR));
    }
    model.texture.clone()
}
