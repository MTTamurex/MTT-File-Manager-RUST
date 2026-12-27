//! Thumbnail and folder preview switches. While a switch is off, a row nested
//! under it offers to delete that kind of stored preview to free disk space.

use crate::infrastructure::disk_cache::{ClearOutcome, ThumbnailDiskCache};
use crate::infrastructure::windows::format_size;
use crate::ui::components::settings_ui::{self, Card, SettingRow, SettingsIcon};
use eframe::egui;
use parking_lot::Mutex;
use rust_i18n::t;
use std::sync::{Arc, OnceLock};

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

#[derive(Clone)]
struct SizeQuery {
    last_pass: u64,
    bytes: Arc<OnceLock<Option<u64>>>,
}

pub(super) fn render(card: &mut Card, app: &mut crate::app::ImageViewerApp) {
    let disk_cache = app.disk_cache.clone();
    // Cover images stay while the other kind of preview may still show them.
    let keep_covers_for_thumbnails = app.show_folder_previews;
    let thumbnails = card.row(|ui| {
        let (changed, ()) = SettingRow::new(&t!("settings.show_thumbnails"))
            .icon(SettingsIcon::Image)
            .toggle_with_body(ui, &mut app.show_thumbnails, |ui, on| {
                if !on {
                    render_clear_row(
                        ui,
                        &disk_cache,
                        CacheKind::Thumbnails,
                        keep_covers_for_thumbnails,
                    );
                }
            });
        if changed {
            switch_changed(ui.ctx(), CacheKind::Thumbnails);
        }
        changed
    });
    if thumbnails && !app.show_thumbnails {
        app.stop_thumbnail_work();
    }
    let keep_covers_for_folders = app.show_thumbnails;
    let folder_previews = card.row(|ui| {
        let (changed, ()) = SettingRow::new(&t!("settings.show_folder_previews"))
            .icon(SettingsIcon::Folder)
            .toggle_with_body(ui, &mut app.show_folder_previews, |ui, on| {
                if !on {
                    render_clear_row(
                        ui,
                        &disk_cache,
                        CacheKind::FolderPreviews,
                        keep_covers_for_folders,
                    );
                }
            });
        if changed {
            switch_changed(ui.ctx(), CacheKind::FolderPreviews);
        }
        if changed || thumbnails {
            crate::ui::media_previews::remember(
                ui.ctx(),
                app.show_thumbnails,
                app.show_folder_previews,
            );
        }
        changed
    });
    if folder_previews && !app.show_folder_previews {
        app.stop_folder_preview_work();
    }
    if thumbnails || folder_previews {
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
    settings_ui::hint(ui, &hint);
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        let running = matches!(state, ClearState::Running);
        let clear = ui.add_enabled(!running, egui::Button::new(button.as_ref()));
        settings_ui::reveal::mark(ui, &button, clear.rect.expand(3.0));
        if clear.clicked() {
            start_clear(
                ui.ctx(),
                disk_cache.clone(),
                kind,
                keep_folder_covers,
                shared.clone(),
            );
        }
        if !running {
            render_cache_size(ui, disk_cache, kind);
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
                    size = format_size(outcome.freed_bytes)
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
}

fn render_cache_size(ui: &mut egui::Ui, disk_cache: &Arc<ThumbnailDiskCache>, kind: CacheKind) {
    let ctx = ui.ctx();
    let id = egui::Id::new(("media_preview_cache_size", kind));
    let pass = ctx.cumulative_pass_nr();
    let start = || SizeQuery {
        last_pass: pass,
        bytes: measure_cache(ctx.clone(), disk_cache.clone(), kind),
    };
    let bytes = ctx.data_mut(|data| {
        let query = data.get_temp_mut_or_insert_with(id, start);
        // Remeasure when this row becomes visible again.
        if pass > query.last_pass + 1 {
            *query = start();
        }
        query.last_pass = pass;
        query.bytes.get().copied()
    });
    let size = match bytes {
        Some(Some(bytes)) => format_size(bytes),
        Some(None) => t!("file_info.unavailable").to_string(),
        None => t!("file_info.calculating").to_string(),
    };
    settings_ui::hint(ui, &t!("settings.cache_size", size = size));
}

fn measure_cache(
    ctx: egui::Context,
    disk_cache: Arc<ThumbnailDiskCache>,
    kind: CacheKind,
) -> Arc<OnceLock<Option<u64>>> {
    // Each request owns its result, so a late read cannot overwrite a newer size.
    let bytes = Arc::new(OnceLock::new());
    let result = bytes.clone();
    let spawned = crate::spawn_named("preview-cache-size", move || {
        let size = match kind {
            CacheKind::Thumbnails => disk_cache.thumbnail_cache_bytes(),
            CacheKind::FolderPreviews => disk_cache.folder_preview_cache_bytes(),
        };
        let _ = result.set(size.ok());
        ctx.request_repaint();
    });
    if spawned.is_err() {
        let _ = bytes.set(None);
    }
    bytes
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
                // Clearing folder previews can also remove their thumbnail covers.
                ctx.data_mut(|data| data.remove_by_type::<SizeQuery>());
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
