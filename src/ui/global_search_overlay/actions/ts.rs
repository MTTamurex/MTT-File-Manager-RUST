//! A search preview can refer to a different file from the details panel.
//! Check its signature independently, even if a row icon was already cached.
use crate::app::ImageViewerApp;
use crate::infrastructure::windows::extract_media_metadata_cancellable;
use crate::ui::preview_panel::ts_preview::{waiting_for_write, Status};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

#[derive(Clone)]
struct Pending {
    path: PathBuf,
    // A search can close while the watcher still guards the requested file.
    // Keep the intent without starting a helper until the guard expires.
    result: Option<Arc<OnceLock<Status>>>,
}

fn id() -> egui::Id {
    egui::Id::new("search_ts_preview")
}

/// A watcher may report a replacement between classification and launch.
pub(crate) fn invalidate(ctx: &egui::Context, path: &Path) {
    ctx.data_mut(|data| {
        if data
            .get_temp::<Pending>(id())
            .is_some_and(|pending| pending.path == path)
        {
            data.remove::<Pending>(id());
        }
    });
}

pub(super) fn request(ctx: &egui::Context, path: PathBuf) {
    if waiting_for_write(ctx, &path) {
        ctx.data_mut(|data| data.insert_temp(id(), Pending { path, result: None }));
        return;
    }
    start(ctx, path);
}

fn start(ctx: &egui::Context, path: PathBuf) {
    let result = Arc::new(OnceLock::new());
    let pending = Arc::downgrade(&result);
    ctx.data_mut(|data| {
        data.insert_temp(
            id(),
            Pending {
                path: path.clone(),
                result: Some(result),
            },
        )
    });
    let ui = ctx.clone();
    let started = std::thread::Builder::new()
        .name("search-ts-preview".into())
        .spawn(move || {
            let cancelled = || pending.strong_count() == 0;
            let classified = |video| {
                if let Some(result) = pending.upgrade() {
                    let _ = result.set(if video { Status::Video } else { Status::Text });
                    ui.request_repaint();
                }
            };
            extract_media_metadata_cancellable(&path, &cancelled, true, &classified);
            if let Some(result) = pending.upgrade() {
                if result.set(Status::Unavailable).is_ok() {
                    ui.request_repaint();
                }
            }
        });
    if started.is_err() {
        ctx.data_mut(|data| data.remove::<Pending>(id()));
    }
}

fn take(ctx: &egui::Context, reopened: bool) -> Option<(PathBuf, Status)> {
    let pending = ctx.data(|data| data.get_temp::<Pending>(id()))?;
    if reopened {
        ctx.data_mut(|data| data.remove::<Pending>(id()));
        return None;
    }
    let Some(result) = pending.result else {
        if !waiting_for_write(ctx, &pending.path) {
            start(ctx, pending.path);
        }
        return None;
    };
    let status = *result.get()?;
    ctx.data_mut(|data| data.remove::<Pending>(id()));
    Some((pending.path, status))
}

pub(in crate::ui::global_search_overlay) fn receive(ctx: &egui::Context, app: &mut ImageViewerApp) {
    match take(ctx, app.global_search.active) {
        Some((path, Status::Text)) => crate::text_viewer::open_text_viewer(path),
        Some((path, Status::Video)) => {
            let _ = app.queue_standalone_video_player(path, 0.0, None);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_preview_waits_for_a_write_and_can_still_be_cancelled() {
        use crate::infrastructure::windows::file_flags::{
            clear_write_activity_for_path, mark_recent_write_activity,
        };
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clip.TS");
        mark_recent_write_activity(&path);
        for _ in 0..5 {
            let _ = ctx.run_ui(Default::default(), |_| {});
        }
        let output = ctx.run_ui(Default::default(), |ui| {
            request(ui.ctx(), path.clone());
            assert_eq!(take(ui.ctx(), false), None);
        });
        let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        assert!(!delay.is_zero() && delay <= std::time::Duration::from_secs(5));
        assert!(ctx.data(|data| data.get_temp::<Pending>(id()).unwrap().result.is_none()));
        invalidate(&ctx, &path);
        assert_eq!(take(&ctx, false), None);
        request(&ctx, path.clone());
        assert_eq!(take(&ctx, true), None);
        clear_write_activity_for_path(&path);
        assert!(ctx.data(|data| data.get_temp::<Pending>(id()).is_none()));
    }

    #[test]
    fn search_preview_only_opens_the_requested_file_once() {
        let ctx = egui::Context::default();
        for (name, status) in [("code.TS", Status::Text), ("clip.ts", Status::Video)] {
            let path = PathBuf::from(name);
            let result = Arc::new(OnceLock::new());
            let insert = || {
                ctx.data_mut(|data| {
                    data.insert_temp(
                        id(),
                        Pending {
                            path: path.clone(),
                            result: Some(result.clone()),
                        },
                    )
                })
            };
            insert();
            assert_eq!(take(&ctx, false), None);
            result.set(status).unwrap();
            invalidate(&ctx, Path::new("other.ts"));
            assert_eq!(take(&ctx, false), Some((path.clone(), status)));
            assert_eq!(take(&ctx, false), None);
            insert();
            invalidate(&ctx, &path);
            assert_eq!(take(&ctx, false), None);
            insert();
            assert_eq!(take(&ctx, true), None);
            assert_eq!(take(&ctx, false), None);
        }
    }
}
