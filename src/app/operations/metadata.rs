//! Media metadata handling
//!
//! This module handles requesting and formatting metadata for selected files.
//!
//! PERFORMANCE CRITICAL: Uses mtime from FileEntry (already loaded during folder scan)
//! instead of calling std::fs::metadata() on the UI thread, which can block indefinitely
//! on OneDrive cloud-only files.

use crate::app::init_workers::MetadataResponse;
use crate::app::state::ImageViewerApp;
use crate::domain::file_entry::{FileEntry, FileVersion};
use crate::infrastructure::windows::{mpeg_ts::has_ts_extension, MediaMetadata};
use crate::ui::preview_panel::ts_preview::{self, Status};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub(crate) struct MetadataRequest {
    path: PathBuf,
    version: FileVersion,
    retry: Retry,
}

enum Retry {
    Initial,
    Waiting(Instant),
    Attempted,
}

impl MetadataRequest {
    fn start(file: &FileEntry, previous: Option<&Self>) -> Self {
        let is_retry = previous.is_some_and(|request| {
            matches_file(file, &request.path, request.version)
                && !matches!(request.retry, Retry::Initial)
        });
        Self {
            path: file.path.clone(),
            version: file.into(),
            retry: if is_retry {
                Retry::Attempted
            } else {
                Retry::Initial
            },
        }
    }

    // A confirmed video may outlive a failed native probe. Allow one more
    // attempt for this selection, without polling a permanently broken file.
    fn retry_video(&mut self, now: Instant) {
        if matches!(self.retry, Retry::Initial) {
            self.retry = Retry::Waiting(now + Duration::from_secs(1));
        }
    }

    fn retry_due(&self, ctx: &eframe::egui::Context, now: Instant) -> bool {
        let Retry::Waiting(deadline) = self.retry else {
            return false;
        };
        if deadline > now {
            crate::ui::app_impl::request_after_delay(ctx, deadline - now);
            return false;
        }
        true
    }
}

fn matches_file(file: &FileEntry, path: &Path, version: FileVersion) -> bool {
    !file.is_dir && file.path == path && FileVersion::from(file) == version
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
        self.columns.invalidate_dimensions(path);
        self.metadata_cache.pop(path);
        if has_ts_extension(path) {
            ts_preview::invalidate(&self.ui_ctx, path);
            crate::ui::global_search_overlay::invalidate_ts_preview(&self.ui_ctx, path);
            if let Some(name) = path.to_str() {
                self.global_search.invalidate_tooltip_thumbnail(name);
            }
        }
        self.metadata_loading.cancel_path(path);
        if self
            .last_metadata_request
            .as_ref()
            .is_some_and(|request| request.path == path)
        {
            self.last_metadata_request = None;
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
            file.is_none_or(|file| !matches_file(file, &read.path, read.version))
                || read.classify_only == panel_visible
        }) {
            self.metadata_loading.cancel();
            self.last_metadata_request = None;
        }
        if self.last_metadata_request.as_ref().is_some_and(|request| {
            file.is_none_or(|file| !matches_file(file, &request.path, request.version))
        }) {
            self.last_metadata_request = None;
            self.selected_metadata = None;
        }
        if !panel_visible {
            self.last_metadata_request = None;
        }
        ts_preview::retain_selection(&self.ui_ctx, selected);
        let Some(file) = file.filter(|file| has_ts_extension(&file.path)) else {
            return;
        };
        let status = ts_preview::classify(&self.ui_ctx, file);
        if ts_preview::take_deferred_open(&self.ui_ctx, file) {
            self.trigger_selected_preview_overlay_action();
        }
        if self.metadata_loading.current().is_none() && status == Some(Status::Loading) {
            if panel_visible {
                self.last_metadata_request = None;
            } else {
                // Only the toolbar needs the signature. Do not load libmpv.
                self.request_selected_metadata(true);
            }
        }
    }

    /// Called after sync_metadata_selection has checked the file version.
    pub(crate) fn needs_metadata_refresh(&self) -> bool {
        if let Some(request) = &self.last_metadata_request {
            return request.retry_due(&self.ui_ctx, Instant::now());
        }
        self.selected_file.as_ref().is_some_and(|file| {
            !file.is_dir && ts_preview::status(&self.ui_ctx, file) != Some(Status::Unavailable)
        })
    }

    pub fn refresh_selected_metadata(&mut self) {
        self.request_selected_metadata(false);
    }

    fn request_selected_metadata(&mut self, classify_only: bool) {
        let Some(file) = self.selected_file.as_ref().filter(|file| !file.is_dir) else {
            self.selected_metadata = None;
            self.last_metadata_request = None;
            self.metadata_loading.cancel();
            return;
        };
        let path = &file.path;
        let ts = has_ts_extension(path);
        if !classify_only {
            self.last_metadata_request = Some(MetadataRequest::start(
                file,
                self.last_metadata_request.as_ref(),
            ));
            self.last_metadata_refresh = Instant::now();
            self.selected_metadata = None;
        }
        // A cached duration cannot identify a .ts file. Require a matching
        // packet signature before reusing the video metadata.
        let signature = ts_preview::classify(&self.ui_ctx, file);
        if ts && matches!(signature, None | Some(Status::Text)) {
            return;
        }
        if let Some((version, meta)) = self.metadata_cache.get(path) {
            if *version == FileVersion::from(file)
                && (!ts || (file.modified != 0 && signature == Some(Status::Video)))
            {
                if !classify_only {
                    self.selected_metadata = Some((path.clone(), meta.clone()));
                }
                return;
            }
        }
        if self.metadata_loading.contains(path) {
            return;
        }
        if ts && ts_preview::waiting_for_write(&self.ui_ctx, path) {
            // Leave the request pending until the scheduled wake-up, rather
            // than permanently marking an edited file as unavailable.
            self.last_metadata_request = None;
            return;
        }
        let started = (ts
            || !crate::infrastructure::windows::file_flags::is_file_unsafe_to_read_fast(path))
            && self
                .metadata_loading
                .start(path.clone(), file.into(), classify_only);
        if ts && !started && signature == Some(Status::Loading) {
            ts_preview::set_status(&self.ui_ctx, file, Status::Unavailable);
            self.last_metadata_request = None;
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
            .filter(|file| matches_file(file, &read.path, read.version))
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
            let status = ts_preview::status(&self.ui_ctx, file);
            if status == Some(Status::Loading) {
                ts_preview::set_status(&self.ui_ctx, file, Status::Unavailable);
                // If a later visible-row probe succeeds, the panel still
                // needs its first metadata read for that video.
                self.last_metadata_request = None;
            }
            if read.classify_only || status != Some(Status::Video) {
                return true;
            }
            if meta.is_empty() {
                if let Some(request) = &mut self.last_metadata_request {
                    request.retry_video(Instant::now());
                }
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
                .put(read.path.clone(), (read.version, meta.clone()));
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
    fn ts_metadata_failure_permits_one_delayed_retry_for_the_same_selection() {
        let ctx = eframe::egui::Context::default();
        let mut file = FileEntry::from_path("clip.TS".into(), false);
        let mut request = MetadataRequest::start(&file, None);
        let now = Instant::now();
        let later = now + Duration::from_secs(1);
        assert!(!request.retry_due(&ctx, now));
        request.retry_video(now);
        assert!(!request.retry_due(&ctx, now));
        assert!(request.retry_due(&ctx, later));
        let mut request = MetadataRequest::start(&file, Some(&request));
        request.retry_video(later);
        assert!(!request.retry_due(&ctx, later + Duration::from_secs(2)));
        file.size += 1;
        let mut replacement = MetadataRequest::start(&file, Some(&request));
        replacement.retry_video(later);
        assert!(replacement.retry_due(&ctx, later + Duration::from_secs(2)));
    }

    #[test]
    fn a_reply_cannot_match_a_replacement_ts_with_the_same_timestamp() {
        let mut file = FileEntry::from_path("file.ts".into(), false);
        file.modified = 42;
        let version = FileVersion::from(&file);
        assert!(matches_file(&file, &file.path, version));
        file.size += 1;
        assert!(!matches_file(&file, &file.path, version));
        file.size -= 1;
        file.created = Some(43);
        assert!(!matches_file(&file, &file.path, version));
    }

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
