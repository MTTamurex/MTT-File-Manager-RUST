//! Google Drive overlay badges, read on a [`StatusCache`] worker.

use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use eframe::egui;

use super::google_drive_shell;
use super::status_cache::StatusCache;
use crate::domain::file_entry::SyncStatus;

fn cache() -> &'static StatusCache {
    static CACHE: OnceLock<StatusCache> = OnceLock::new();
    CACHE.get_or_init(|| {
        StatusCache::spawn("google-drive-status", |com_ready| {
            let mut overlays = if com_ready {
                google_drive_shell::load_overlays()
            } else {
                Vec::new()
            };
            let mut loaded_at = Instant::now();
            move |path: &Path| {
                // Retry registrations after Drive starts or updates during this session.
                if com_ready && loaded_at.elapsed() >= Duration::from_secs(60) {
                    overlays = google_drive_shell::load_overlays();
                    loaded_at = Instant::now();
                }
                Some(google_drive_shell::query_status(&overlays, path).unwrap_or(SyncStatus::None))
            }
        })
    })
}

pub(super) fn cached_status(path: &Path, ctx: &egui::Context) -> SyncStatus {
    cache().cached(path, ctx).unwrap_or(SyncStatus::None)
}

pub(crate) fn google_drive_status_on_worker(path: &Path) -> Option<SyncStatus> {
    cache().read_on_worker(path)
}
