//! Thumbnail and folder preview switches. While a switch is off, a row nested
//! under it offers to delete that kind of stored preview to free disk space.

use crate::infrastructure::disk_cache::{ClearOutcome, ThumbnailDiskCache};
use crate::ui::components::settings_ui;
use crate::ui::theme;
use eframe::egui::{self, RichText};
use parking_lot::Mutex;
use rust_i18n::t;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum CacheKind {
    Thumbnails,
    FolderPreviews,
}

#[derive(Clone, Copy)]
enum ClearState {
    Idle,
    Running,
    Done(ClearOutcome),
    Failed,
}

type SharedClearState = Arc<Mutex<ClearState>>;

pub(super) fn render(ui: &mut egui::Ui, app: &mut crate::app::ImageViewerApp) {
    let thumbnails = settings_ui::toggle_row(
        ui,
        &t!("settings.show_thumbnails"),
        &mut app.show_thumbnails,
    );
    if thumbnails {
        switch_changed(ui.ctx(), CacheKind::Thumbnails);
        if !app.show_thumbnails {
            app.stop_thumbnail_work();
        }
    }
    if !app.show_thumbnails {
        // Cover images stay while folder previews still use them.
        let keep_folder_covers = app.show_folder_previews;
        render_clear_row(
            ui,
            &app.disk_cache,
            CacheKind::Thumbnails,
            keep_folder_covers,
        );
    }
    let folder_previews = settings_ui::toggle_row(
        ui,
        &t!("settings.show_folder_previews"),
        &mut app.show_folder_previews,
    );
    if folder_previews {
        switch_changed(ui.ctx(), CacheKind::FolderPreviews);
        if !app.show_folder_previews {
            app.stop_folder_preview_work();
        }
    }
    if !app.show_folder_previews {
        // Cover images stay while thumbnails may show them.
        let keep_folder_covers = app.show_thumbnails;
        render_clear_row(
            ui,
            &app.disk_cache,
            CacheKind::FolderPreviews,
            keep_folder_covers,
        );
    }
    if thumbnails || folder_previews {
        crate::ui::media_previews::remember(
            ui.ctx(),
            app.show_thumbnails,
            app.show_folder_previews,
        );
        app.save_preferences();
        app.save_preferences_async();
    }
}

/// A finished clear's message no longer describes the cache once the switch
/// has changed: previews may have been stored while it was on.
fn switch_changed(ctx: &egui::Context, kind: CacheKind) {
    let shared = shared_state(ctx, kind);
    let mut state = shared.lock();
    if !matches!(*state, ClearState::Running) {
        *state = ClearState::Idle;
    }
}

fn render_clear_row(
    ui: &mut egui::Ui,
    disk_cache: &Arc<ThumbnailDiskCache>,
    kind: CacheKind,
    keep_folder_covers: bool,
) {
    const INDENT: f32 = 36.0;
    let (hint, button) = match kind {
        CacheKind::Thumbnails => (
            t!("settings.thumbnail_cache_hint"),
            t!("settings.clear_thumbnail_cache"),
        ),
        CacheKind::FolderPreviews => (
            t!("settings.folder_preview_cache_hint"),
            t!("settings.clear_folder_preview_cache"),
        ),
    };
    let shared = shared_state(ui.ctx(), kind);
    let state = *shared.lock();
    ui.horizontal(|ui| {
        ui.add_space(INDENT);
        ui.vertical(|ui| {
            ui.label(
                RichText::new(hint)
                    .size(12.0)
                    .color(theme::secondary_text_color(ui.ctx())),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let running = matches!(state, ClearState::Running);
                if ui
                    .add_enabled(!running, egui::Button::new(button.as_ref()))
                    .clicked()
                {
                    start_clear(
                        ui.ctx(),
                        disk_cache.clone(),
                        kind,
                        keep_folder_covers,
                        shared.clone(),
                    );
                }
                match state {
                    ClearState::Idle => {}
                    ClearState::Running => {
                        ui.spinner();
                        ui.label(t!("settings.cache_clearing"));
                    }
                    ClearState::Done(outcome) if outcome.space_reclaimed => {
                        ui.label(t!(
                            "settings.cache_cleared",
                            size = crate::infrastructure::windows::format_size(outcome.freed_bytes)
                        ));
                    }
                    ClearState::Done(_) => {
                        ui.label(t!("settings.cache_cleared_space_pending"));
                    }
                    ClearState::Failed => {
                        ui.label(t!("settings.cache_clear_failed"));
                    }
                }
            });
        });
    });
    ui.add_space(6.0);
}

fn shared_state(ctx: &egui::Context, kind: CacheKind) -> SharedClearState {
    let id = egui::Id::new(("media_preview_cache_clear", kind));
    ctx.data_mut(|data| {
        data.get_temp_mut_or_insert_with(id, || Arc::new(Mutex::new(ClearState::Idle)))
            .clone()
    })
}

/// Runs off the UI thread: VACUUM rewrites the whole database file.
fn start_clear(
    ctx: &egui::Context,
    disk_cache: Arc<ThumbnailDiskCache>,
    kind: CacheKind,
    keep_folder_covers: bool,
    shared: SharedClearState,
) {
    *shared.lock() = ClearState::Running;
    let ctx = ctx.clone();
    let spawned = std::thread::Builder::new()
        .name("preview-cache-clear".to_string())
        .spawn({
            let shared = shared.clone();
            move || {
                let result = match kind {
                    CacheKind::Thumbnails => disk_cache.clear_thumbnails(keep_folder_covers),
                    CacheKind::FolderPreviews => {
                        disk_cache.clear_folder_previews(keep_folder_covers)
                    }
                };
                *shared.lock() = match result {
                    Ok(outcome) => ClearState::Done(outcome),
                    Err(error) => {
                        log::warn!("[Cache] Clearing stored previews failed: {:?}", error);
                        ClearState::Failed
                    }
                };
                ctx.request_repaint();
            }
        });
    if spawned.is_err() {
        *shared.lock() = ClearState::Failed;
    }
}
