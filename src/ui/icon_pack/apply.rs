use crate::app::ImageViewerApp;
use crate::domain::file_entry::IconSize;
use crate::domain::icon_area::IconArea;
use crate::domain::icon_pack::IconStyle;
use eframe::egui;

impl ImageViewerApp {
    /// Pack and line weight chosen in the settings.
    pub(crate) fn icon_style(&self) -> IconStyle {
        IconStyle {
            pack: self.icon_pack,
            weight: self.icon_weight,
        }
    }

    /// Switches icon packs, line weights or pack areas at runtime.
    pub(crate) fn apply_icon_pack(&mut self, ctx: &egui::Context) {
        super::remember(ctx, self.icon_style(), self.icon_areas);
        self.push_folder_icon(ctx);
        ctx.request_repaint();
    }

    /// Keeps the shared list folder texture in step with the theme and folder
    /// colour. Returns false when list folders do not use a pack.
    pub(crate) fn sync_pack_folder_icon(&mut self, ctx: &egui::Context) -> bool {
        let Some(folder) = super::folder_texture(ctx, IconArea::Folders) else {
            return false;
        };
        let stale = self
            .cache_manager
            .folder_icon_texture
            .as_ref()
            .is_none_or(|current| current.id() != folder.id());
        if stale {
            self.item_icon_loader.set_folder_texture(folder.clone());
            self.cache_manager.folder_icon_texture = Some(folder);
        }
        true
    }

    /// "This PC" icon for `area`: the pack icon, or the Windows one.
    pub(crate) fn computer_icon_in(
        &self,
        ctx: &egui::Context,
        area: IconArea,
    ) -> Option<egui::TextureHandle> {
        super::id_texture(ctx, area, super::IconId::Computer, IconSize::Large)
            .or_else(|| self.cache_manager.computer_icon.clone())
    }
}
