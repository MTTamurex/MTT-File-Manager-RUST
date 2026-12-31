use super::IconLoader;
use crate::infrastructure::folder_compose::FolderComposer;
use crate::ui::theme::MIN_GRID_THUMBNAIL_BUCKET;
use eframe::egui;

impl IconLoader {
    /// Use the same source resolution and sampling as a loaded open preview.
    /// All regular folders share this texture until the artwork changes.
    pub(crate) fn set_grid_folder_icon(&mut self, ctx: &egui::Context, composer: &FolderComposer) {
        let (pixels, w, h) = composer.compose_empty_for_size(MIN_GRID_THUMBNAIL_BUCKET);
        self.grid_folder_icon_texture = Some(ctx.load_texture(
            "grid_folder",
            egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &pixels),
            egui::TextureOptions::LINEAR,
        ));
    }

    pub(crate) fn grid_folder_icon(&self) -> Option<&egui::TextureHandle> {
        self.grid_folder_icon_texture
            .as_ref()
            .or_else(|| self.folder_icon())
    }
}

#[test]
fn open_grid_reuses_the_full_size_icon_until_the_color_or_pack_changes() {
    use crate::domain::folder_appearance::FolderAppearance;
    let ctx = egui::Context::default();
    let mut icons = IconLoader::new();
    for color in [
        FolderAppearance::Original,
        FolderAppearance::Custom([80, 104, 125]),
    ] {
        let composer = FolderComposer::try_new().unwrap().with_appearance(color);
        let (pixels, w, h) = composer.compose_empty();
        icons.set_folder_icon(&ctx, &pixels, w, h);
        let regular = icons.folder_icon().unwrap().clone();
        assert_eq!(icons.grid_folder_icon().unwrap().id(), regular.id());
        icons.set_grid_folder_icon(&ctx, &composer);
        let grid = icons.grid_folder_icon().unwrap().clone();
        assert_eq!(grid.size(), [512, 346]);
        assert_eq!(icons.folder_icon().unwrap().id(), regular.id());
        assert_eq!(icons.native_folder_icon().unwrap().id(), regular.id());
        icons.clear();
        assert_eq!(icons.grid_folder_icon().unwrap().id(), grid.id());
    }
    let pack = ctx.load_texture(
        "pack",
        egui::ColorImage::filled([32, 32], egui::Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    icons.set_folder_texture(pack.clone());
    assert_eq!(icons.grid_folder_icon().unwrap().id(), pack.id());
}
