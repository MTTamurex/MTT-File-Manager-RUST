//! Media metadata handling
//!
//! This module handles requesting and formatting metadata for selected files.
//!
//! PERFORMANCE CRITICAL: Uses mtime from FileEntry (already loaded during folder scan)
//! instead of calling std::fs::metadata() on the UI thread, which can block indefinitely
//! on OneDrive cloud-only files.

use crate::app::init_workers::MetadataResponse;
use crate::app::state::ImageViewerApp;
use crate::domain::file_entry::FileEntry;
use crate::infrastructure::windows::{mpeg_ts::has_ts_extension, MediaMetadata};
use crate::ui::preview_panel::ts_preview::{self, Status};
use std::path::Path;

fn matches_file(file: &FileEntry, path: &Path, modified: u64) -> bool {
    !file.is_dir && file.path == path && file.modified == modified
}

/// A TS probe may return useful partial data. Show it now, but let the next
/// selection retry if the duration or frame dimensions were unavailable.
fn cacheable_metadata(path: &Path, meta: &MediaMetadata) -> bool {
    !has_ts_extension(path)
        || (meta.duration_100ns.is_some() && meta.width.is_some() && meta.height.is_some())
}

impl ImageViewerApp {
    /// Cloud completions and watcher events invalidate only the affected file.
    /// The panel issues a fresh request if that file is still selected.
    pub(super) fn invalidate_metadata_for_path(&mut self, path: &Path) {
        self.metadata_cache.pop(path);
        ts_preview::invalidate(&self.ui_ctx, path);
        self.metadata_loading.cancel_path(path);
        if self.last_metadata_path.as_deref() == Some(path) {
            self.last_metadata_path = None;
        }
        if self
            .selected_metadata
            .as_ref()
            .is_some_and(|(p, _)| p == path)
        {
            self.selected_metadata = None;
        }
    }

    /// Run even for cache hits, folders and a closed panel, which do not issue
    /// another metadata read to interrupt the previous one.
    pub(crate) fn sync_metadata_selection(&mut self, panel_visible: bool) {
        let file = self.selected_file.as_ref().filter(|file| !file.is_dir);
        let selected = file.map(|file| file.path.as_path());
        if self.metadata_loading.current().is_some_and(|read| {
            selected != Some(&read.path)
                || file.is_some_and(|file| file.modified != read.modified)
                || read.classify_only == panel_visible
        }) {
            self.metadata_loading.cancel();
            self.last_metadata_path = None;
        }
        if self.last_metadata_path.as_deref() != selected || !panel_visible {
            self.last_metadata_path = None;
        }
        ts_preview::retain_selection(&self.ui_ctx, selected);
        if !panel_visible
            && self.metadata_loading.current().is_none()
            && file.is_some_and(|file| {
                has_ts_extension(&file.path)
                    && ts_preview::status(&self.ui_ctx, file) == Some(Status::Loading)
            })
        {
            // Only the toolbar needs the signature. Do not load libmpv.
            self.request_selected_metadata(true);
        }
    }

    pub fn refresh_selected_metadata(&mut self) {
        self.request_selected_metadata(false);
    }

    fn request_selected_metadata(&mut self, classify_only: bool) {
        let Some(file) = self.selected_file.as_ref().filter(|file| !file.is_dir) else {
            self.selected_metadata = None;
            self.last_metadata_path = None;
            self.metadata_loading.cancel();
            return;
        };
        let path = &file.path;
        let ts = has_ts_extension(path);
        if !classify_only {
            self.last_metadata_path = Some(path.clone());
            self.last_metadata_refresh = std::time::Instant::now();
            self.selected_metadata = None;
        }
        if let Some((modified, meta)) = self.metadata_cache.get(path) {
            if *modified == file.modified {
                if ts {
                    ts_preview::set_status(&self.ui_ctx, file, Status::Video);
                }
                if !classify_only {
                    self.selected_metadata = Some((path.clone(), meta.clone()));
                }
                return;
            }
        }
        if ts
            && matches!(
                ts_preview::classify(&self.ui_ctx, file),
                None | Some(Status::Text)
            )
        {
            return;
        }
        if self.metadata_loading.contains(path) {
            return;
        }
        let started =
            !crate::infrastructure::windows::file_flags::is_file_unsafe_to_read_fast(path)
                && self
                    .metadata_loading
                    .start(path.clone(), file.modified, classify_only);
        if ts && !started {
            ts_preview::set_status(&self.ui_ctx, file, Status::Unavailable);
        }
    }

    pub(super) fn apply_metadata_response(&mut self, response: MetadataResponse) -> bool {
        let id = match &response {
            MetadataResponse::Classified(id, _) | MetadataResponse::Finished(id, _) => *id,
        };
        let Some(read) = self.metadata_loading.current().filter(|read| read.id == id) else {
            return false;
        };
        let Some(file) = self
            .selected_file
            .as_ref()
            .filter(|file| matches_file(file, &read.path, read.modified))
        else {
            return false;
        };
        let meta = match response {
            MetadataResponse::Classified(_, video) => {
                let status = if video { Status::Video } else { Status::Text };
                ts_preview::set_status(&self.ui_ctx, file, status);
                return true;
            }
            MetadataResponse::Finished(_, meta) => *meta,
        };
        let Some(read) = self.metadata_loading.finish(id) else {
            return false;
        };
        if has_ts_extension(&read.path) {
            if ts_preview::status(&self.ui_ctx, file) == Some(Status::Loading) {
                ts_preview::set_status(&self.ui_ctx, file, Status::Unavailable);
            }
            if read.classify_only || meta.is_empty() {
                return true;
            }
        } else if meta.is_empty()
            && crate::infrastructure::onedrive::is_cloud_sync_path(&read.path)
            && !crate::infrastructure::onedrive::is_locally_available(&read.path)
        {
            return true;
        }
        if cacheable_metadata(&read.path, &meta) {
            self.metadata_cache
                .put(read.path.clone(), (read.modified, meta.clone()));
        }
        self.selected_metadata = Some((read.path, meta));
        true
    }

    pub fn format_media_duration(ticks_100ns: u64) -> String {
        // 1 tick = 100ns; 10_000_000 ticks = 1s
        let total_seconds = ticks_100ns / 10_000_000;
        let hours = total_seconds / 3600;
        let minutes = (total_seconds % 3600) / 60;
        let seconds = total_seconds % 60;

        if hours > 0 {
            format!("{:02}:{:02}:{:02}", hours, minutes, seconds)
        } else {
            format!("{:02}:{:02}", minutes, seconds)
        }
    }

    pub fn format_bitrate(bps: u32) -> String {
        let bps = bps as f64;
        if bps >= 1_000_000.0 {
            format!("{:.1} Mbps", bps / 1_000_000.0)
        } else if bps >= 1_000.0 {
            format!("{:.0} Kbps", bps / 1_000.0)
        } else {
            format!("{:.0} bps", bps)
        }
    }

    pub fn approximate_bitrate(size_bytes: u64, duration_100ns: u64) -> Option<u32> {
        if duration_100ns == 0 {
            return None;
        }
        let seconds = duration_100ns as f64 / 10_000_000.0;
        if seconds <= 0.0 {
            return None;
        }
        let bits_per_sec = (size_bytes as f64 * 8.0) / seconds;
        Some(bits_per_sec.max(0.0) as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cache_ts_after_duration_and_resolution_are_available() {
        let video = Path::new("clip.TS");
        let mut meta = MediaMetadata::default();
        assert!(!cacheable_metadata(video, &meta));
        assert!(cacheable_metadata(Path::new("clip.mp4"), &meta));
        meta.width = Some(1280);
        meta.height = Some(720);
        assert!(!cacheable_metadata(video, &meta));
        meta.duration_100ns = Some(10_000_000);
        assert!(cacheable_metadata(video, &meta));
    }
}
