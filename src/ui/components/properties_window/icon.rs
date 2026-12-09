//! Turns the decoded shell icon into a texture, once, on the UI thread.
use crate::app::properties::model::WindowModel;
use eframe::egui;

pub fn ensure_texture(ctx: &egui::Context, model: &mut WindowModel) {
    if model.texture.is_some() {
        return;
    }
    let Some(icon) = &model.icon else {
        return;
    };
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [icon.width as usize, icon.height as usize],
        &icon.rgba,
    );
    model.texture = Some(ctx.load_texture("properties_icon", image, egui::TextureOptions::LINEAR));
}
