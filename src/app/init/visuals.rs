use crate::app::init_workers::{
    font_definitions_with_embedded_icons, spawn_file_icon_cache_gc_worker,
};
use crate::app::ImageViewerApp;
use crate::infrastructure::icon_disk_cache::IconDiskCache;
use crate::workers::thumbnail::{spawn_thumbnail_workers, ThumbnailWorkerResult};
use eframe::egui;
use std::sync::Arc;

impl ImageViewerApp {
    /// Complete before returning to eframe. The listing worker only publishes
    /// entries; the UI consumes them and requests artwork on subsequent frames.
    pub(super) fn finish_startup_visuals(
        &mut self,
        ctx: &egui::Context,
        language: &str,
        img_tx: crossbeam_channel::Sender<ThumbnailWorkerResult>,
        icon_disk_cache: Arc<IconDiskCache>,
        custom_folder_icon: (Vec<u8>, u32, u32),
    ) {
        let start = std::time::Instant::now();
        spawn_thumbnail_workers(
            self.thumbnail_queue.clone(),
            img_tx,
            ctx.clone(),
            self.thumbnail_generation_gate.clone(),
            self.disk_cache.clone(),
            self.file_operation_state.pending_deletions.clone(),
            self.bulk_thumbnail_progress.clone(),
            self.bulk_thumbnail_completed.clone(),
            self.bulk_thumbnail_session.clone(),
            self.thumbnail_pipeline_shutdown.clone(),
        );
        log::info!(
            "[STARTUP] thumbnail_workers step_ms={}",
            start.elapsed().as_millis()
        );
        spawn_file_icon_cache_gc_worker(icon_disk_cache);

        let mut initial_fonts = font_definitions_with_embedded_icons();
        crate::ui::fonts::install_startup_chinese_font(&mut initial_fonts, language);
        ctx.set_fonts(initial_fonts);

        let (pixels, width, height) = custom_folder_icon;
        self.item_icon_loader
            .set_folder_icon(ctx, &pixels, width, height);
        self.item_icon_loader.preload_special_folder_icons();
        self.item_icon_loader
            .set_cloud_root_icon_resources(&self.drive_state.cloud_roots);
        self.cache_manager
            .set_folder_icon(ctx, &pixels, width, height);

        crate::ui::icon_pack::remember(ctx, self.icon_style(), self.icon_areas);
        if self.folder_preview_variant() != Default::default() {
            self.apply_folder_appearance(ctx);
        } else if self.icon_pack.is_custom() {
            self.push_folder_icon(ctx);
        }
        crate::ui::list_stripes::remember(ctx, self.list_stripes_enabled);
        crate::ui::media_previews::remember(ctx, self.show_thumbnails, self.show_folder_previews);
        crate::ui::date_age_colors::remember(ctx, self.date_age_colors);
        crate::ui::drive_usage_colors::remember(ctx, self.drive_usage_colors);
        crate::ui::file_type_colors::remember(ctx, &self.file_type_colors);
        crate::ui::item_border_colors::remember(ctx, self.item_border_colors);
        if self.always_on_top {
            crate::ui::always_on_top::apply(ctx, true);
        }
        crate::ui::clipboard_feedback::remember(ctx, self.clipboard_highlights);
    }
}
