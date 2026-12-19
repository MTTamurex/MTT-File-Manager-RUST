//! Folder previews: cache-first display and asynchronous source validation.
//!
//! `cache_first` reads only RAM/SQLite. This source worker validates snapshots
//! and composes missing/changed artwork through the content-thumbnail pipeline.

mod cache_first;
mod content_thumbnail_cache;
mod types;
pub use cache_first::spawn_folder_preview_cache_worker;
use types::FolderPreviewRequestMode;
pub use types::{FolderPreviewData, FolderPreviewRequest};
mod ram_preview;
pub use ram_preview::CachedFolderPreview;

use crate::infrastructure::disk_cache::{FolderPreviewPixels, ThumbnailDiskCache};
use crate::infrastructure::folder_compose::FolderComposer;
use crate::workers::thumbnail::processing::{get_bucket_size, resize_to_bucket};
use content_thumbnail_cache::try_cached_content_thumbnail;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Instant, UNIX_EPOCH};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

#[derive(Default)]
pub struct FolderPreviewTraceCounters {
    requests: AtomicU64,
    duplicate_skips: AtomicU64,
    debounce_skips: AtomicU64,
    invalidations: AtomicU64,
    uploads: AtomicU64,
    upload_no_cache: AtomicU64,
    upload_size_diff: AtomicU64,
    lru_evictions: AtomicU64,
    db_writes: AtomicU64,
    composes: AtomicU64,
    sample_path: parking_lot::Mutex<Option<std::path::PathBuf>>,
}

#[derive(Clone, Default)]
pub struct FolderPreviewTraceSnapshot {
    pub requests: u64,
    pub duplicate_skips: u64,
    pub debounce_skips: u64,
    pub invalidations: u64,
    pub uploads: u64,
    pub upload_no_cache: u64,
    pub upload_size_diff: u64,
    pub lru_evictions: u64,
    pub db_writes: u64,
    pub composes: u64,
    pub sample_path: Option<std::path::PathBuf>,
}

impl FolderPreviewTraceCounters {
    #[inline]
    pub fn record_request(&self) {
        self.requests.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_request_path(&self, path: &std::path::Path) {
        let mut slot = self.sample_path.lock();
        if slot.is_none() {
            *slot = Some(path.to_path_buf());
        }
    }

    #[inline]
    pub fn record_duplicate_skip(&self) {
        self.duplicate_skips.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_debounce_skip(&self) {
        self.debounce_skips.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_invalidation(&self) {
        self.invalidations.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_upload(&self) {
        self.uploads.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_upload_no_cache(&self) {
        self.upload_no_cache.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_upload_size_diff(&self) {
        self.upload_size_diff.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_lru_eviction(&self) {
        self.lru_evictions.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_db_write(&self) {
        self.db_writes.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_compose(&self) {
        self.composes.fetch_add(1, Ordering::Relaxed);
    }

    pub fn take_snapshot(&self) -> FolderPreviewTraceSnapshot {
        FolderPreviewTraceSnapshot {
            requests: self.requests.swap(0, Ordering::Relaxed),
            duplicate_skips: self.duplicate_skips.swap(0, Ordering::Relaxed),
            debounce_skips: self.debounce_skips.swap(0, Ordering::Relaxed),
            invalidations: self.invalidations.swap(0, Ordering::Relaxed),
            uploads: self.uploads.swap(0, Ordering::Relaxed),
            upload_no_cache: self.upload_no_cache.swap(0, Ordering::Relaxed),
            upload_size_diff: self.upload_size_diff.swap(0, Ordering::Relaxed),
            lru_evictions: self.lru_evictions.swap(0, Ordering::Relaxed),
            db_writes: self.db_writes.swap(0, Ordering::Relaxed),
            composes: self.composes.swap(0, Ordering::Relaxed),
            sample_path: self.sample_path.lock().take(),
        }
    }
}

/// M-19: RAII guard — ensures `CoUninitialize` runs even if the worker panics.
/// Tracks whether `CoInitializeEx` succeeded to avoid calling `CoUninitialize`
/// on a failed init (which is UB per COM contract).
struct ComGuard {
    initialized: bool,
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialized {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Spawns a folder preview worker thread
///
/// # Arguments
/// * `rx` - Receiver for folder paths to process
/// * `tx` - Sender for processed preview data
/// * `ctx` - egui Context for repaint requests
/// * `disk_cache` - SQLite disk cache for persistent folder preview storage
/// * `composer` - Pre-decoded folder layers for custom composition
pub fn spawn_folder_preview_worker(
    rx: crossbeam_channel::Receiver<FolderPreviewRequest>,
    tx: Sender<FolderPreviewData>,
    ctx: egui::Context,
    disk_cache: Arc<ThumbnailDiskCache>,
    composer: Arc<FolderComposer>,
    trace: Arc<FolderPreviewTraceCounters>,
) {
    // Share decoded artwork and bucket layers across all preview workers.
    static VARIANT_COMPOSERS: [std::sync::OnceLock<Option<FolderComposer>>; 5] =
        [const { std::sync::OnceLock::new() }; 5];
    // Smaller-than-default stack: this worker only runs Shell/COM calls and a
    // few alpha-blend passes; 512 KB is comfortably enough and saves ~512 KB of
    // committed RAM per worker compared to the 1 MB default commit on Windows.
    if let Err(e) = std::thread::Builder::new()
        .name("folder-preview-worker".to_string())
        .stack_size(512 * 1024)
        .spawn(move || {
            // M-19: RAII guard — CoUninitialize guaranteed on normal exit AND panic
            let _com = unsafe {
                let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
                ComGuard {
                    initialized: hr.is_ok(),
                }
            };
            let _wic = crate::workers::thumbnail::extraction::stage2_wic::WicContext::new();

            // Empty DashMap — content thumbnail extraction doesn't need deletion tracking
            let empty_deletions = dashmap::DashMap::new();
            let mut last_repaint = Instant::now();
            let mut last_background_state: Option<bool> = None;

            while let Ok(request) = rx.recv() {
                let FolderPreviewRequest {
                    cached_preview: _,
                    validation_source,
                    validity,
                    path,
                    size_px,
                    cover_path,
                    mode,
                } = request;
                if !validity.is_current() {
                    continue;
                }
                let bucket_size = get_bucket_size(size_px);
                let appearance = crate::ui::folder_appearance::current(&ctx);
                let composer =
                    if appearance != crate::domain::folder_appearance::FolderAppearance::Original {
                        VARIANT_COMPOSERS[appearance as usize]
                            .get_or_init(|| {
                                FolderComposer::try_new()
                                    .map(|composer| composer.with_appearance(appearance))
                            })
                            .as_ref()
                            .unwrap_or(composer.as_ref())
                    } else {
                        composer.as_ref()
                    };

                if crate::infrastructure::windows::is_windows_system_path(&path.to_string_lossy()) {
                    let (mut rgba_data, width, height) =
                        composer.compose_empty_for_size(bucket_size);
                    crate::domain::thumbnail::premultiply_rgba_in_place(&mut rgba_data);
                    let _ = tx.send(FolderPreviewData {
                        validation_pending: false,
                        replace_existing: mode == FolderPreviewRequestMode::ValidateCached,
                        cache_source: None,
                        retry_after_source_change: false,
                        cover_path: None,
                        validity,
                        appearance,
                        path,
                        rgba_data: std::sync::Arc::new(rgba_data),
                        width,
                        height,
                        premultiplied: true,
                    });
                    throttle_repaint(&ctx, &mut last_repaint);
                    continue;
                }

                let background_io = crate::infrastructure::io_priority::background_io_useful(&path);
                if last_background_state != Some(background_io) {
                    let priority = if background_io {
                        crate::infrastructure::io_priority::IOPriority::Background
                    } else {
                        crate::infrastructure::io_priority::IOPriority::Prefetch
                    };
                    crate::infrastructure::io_priority::set_thread_priority(priority);
                    last_background_state = Some(background_io);
                }

                // Skip cloud-only sync-provider folders — Shell API can block on network I/O.
                if crate::infrastructure::onedrive::is_cloud_sync_path(&path)
                    && !crate::infrastructure::onedrive::is_locally_available(&path)
                {
                    let _ = tx.send(FolderPreviewData {
                        validation_pending: false,
                        replace_existing: mode == FolderPreviewRequestMode::ValidateCached,
                        cache_source: None,
                        retry_after_source_change: false,
                        cover_path: None,
                        validity,
                        appearance,
                        path,
                        rgba_data: std::sync::Arc::new(Vec::new()),
                        width: 0,
                        height: 0,
                        premultiplied: false,
                    });
                    throttle_repaint(&ctx, &mut last_repaint);
                    continue;
                }

                // Cover identity and exact metadata are part of every color's cache key.
                let cover_path = cover_path
                    .or_else(|| crate::infrastructure::windows::find_folder_preview_item(&path));
                let source = crate::infrastructure::disk_cache::FolderPreviewSource::capture(
                    &path,
                    cover_path.as_deref(),
                );
                // An unchanged snapshot only needs a terminal completion, not
                // another SQLite read, decode, or GPU upload.
                if mode == FolderPreviewRequestMode::ValidateCached
                    && source.is_some()
                    && source == validation_source
                {
                    let _ = tx.send(FolderPreviewData {
                        validation_pending: false,
                        replace_existing: true,
                        cache_source: source,
                        retry_after_source_change: false,
                        cover_path,
                        validity,
                        appearance,
                        path,
                        rgba_data: Arc::new(Vec::new()),
                        width: 0,
                        height: 0,
                        premultiplied: true,
                    });
                    throttle_repaint(&ctx, &mut last_repaint);
                    continue;
                }
                let cache_start = Instant::now();
                if let Some((rgba_data, width, height, _created_at)) =
                    source.as_ref().and_then(|source| {
                        disk_cache.get_folder_preview_for_source(
                            &path,
                            bucket_size,
                            appearance,
                            source,
                        )
                    })
                {
                    // The cache API validates source freshness after decoding.
                    if mode == FolderPreviewRequestMode::RecomposeIfCacheMiss {
                        log::debug!(
                            "[FOLDER PREVIEW] DB HIT {:?}; re-compose not needed",
                            path.file_name().unwrap_or_default(),
                        );
                        let _ = tx.send(FolderPreviewData {
                            validation_pending: false,
                            replace_existing: false,
                            cache_source: None,
                            retry_after_source_change: false,
                            cover_path: cover_path.clone(),
                            validity,
                            appearance,
                            path,
                            rgba_data: std::sync::Arc::new(Vec::new()),
                            width: 0,
                            height: 0,
                            premultiplied: false,
                        });
                        throttle_repaint(&ctx, &mut last_repaint);
                        continue;
                    }

                    log::debug!(
                        "[FOLDER PREVIEW] DB HIT {:?} ({}x{}, {:.1}ms)",
                        path.file_name().unwrap_or_default(),
                        width,
                        height,
                        cache_start.elapsed().as_secs_f64() * 1000.0
                    );
                    // Disk cache stores straight-alpha RGBA.
                    // Premultiply only for the GPU upload path.
                    let mut rgba_data = rgba_data;
                    crate::domain::thumbnail::premultiply_rgba_in_place(&mut rgba_data);
                    let _ = tx.send(FolderPreviewData {
                        validation_pending: false,
                        replace_existing: mode == FolderPreviewRequestMode::ValidateCached,
                        cache_source: source,
                        retry_after_source_change: false,
                        cover_path: cover_path.clone(),
                        validity,
                        appearance,
                        path,
                        rgba_data: std::sync::Arc::new(rgba_data),
                        width,
                        height,
                        premultiplied: true,
                    });
                    throttle_repaint(&ctx, &mut last_repaint);
                    continue;
                } else {
                    log::debug!(
                        "[FOLDER PREVIEW] DB MISS {:?} ({:.1}ms)",
                        path.file_name().unwrap_or_default(),
                        cache_start.elapsed().as_secs_f64() * 1000.0
                    );
                }

                // SLOW PATH: Custom composition (primary) → Shell API (fallback)
                let io_priority = if background_io {
                    crate::infrastructure::io_priority::IOPriority::Background
                } else {
                    crate::infrastructure::io_priority::IOPriority::Prefetch
                };

                // Try custom composition first; fall back to empty (back+front only) for folders
                // without media. Shell API is no longer used — we always use our own folder assets.
                //
                // IMPORTANT: When the media file exists but is UnsafeToRead (active
                // download/torrent), we show compose_empty() as a placeholder but do
                // NOT persist it to SQLite. This ensures the next request retries
                // extraction instead of serving a stale empty preview from the DB.
                trace.record_compose();
                let compose_result = try_custom_compose(
                    &path,
                    cover_path.as_deref(),
                    composer,
                    &disk_cache,
                    bucket_size,
                    io_priority,
                    &empty_deletions,
                    &validity,
                );
                let (mut rgba_data, width, height, should_cache) = match compose_result {
                    // Same as an invalidated request in the queue: no result.
                    ComposeOutcome::Cancelled => continue,
                    ComposeOutcome::Success(data) => (data.0, data.1, data.2, true),
                    ComposeOutcome::NoMedia => {
                        let empty = composer.compose_empty_for_size(bucket_size);
                        (empty.0, empty.1, empty.2, true)
                    }
                    ComposeOutcome::MediaUnsafe => {
                        let empty = composer.compose_empty_for_size(bucket_size);
                        (empty.0, empty.1, empty.2, false) // Do NOT persist placeholder
                    }
                    ComposeOutcome::KnownCoverUnavailable => {
                        let empty = composer.compose_empty_for_size(bucket_size);
                        (empty.0, empty.1, empty.2, false) // Cover cache may be stale; retry later.
                    }
                };

                // The checked write validates again after releasing the writer
                // lock, including early returns that preserve a larger variant.
                let retry_after_source_change = match source.as_ref() {
                    // Capture failed (folder vanished mid-flight) — nothing to re-validate.
                    None => mode == FolderPreviewRequestMode::ValidateCached,
                    Some(source) => {
                        let source_fresh = if should_cache {
                            trace.record_db_write();
                            disk_cache.put_folder_preview_checked(
                                &path,
                                bucket_size,
                                FolderPreviewPixels {
                                    rgba: &rgba_data,
                                    width,
                                    height,
                                },
                                appearance,
                                source,
                                &validity,
                            )
                        } else {
                            source.is_current()
                        };
                        !source_fresh
                    }
                };
                if retry_after_source_change {
                    rgba_data.clear();
                }
                crate::domain::thumbnail::premultiply_rgba_in_place(&mut rgba_data);
                let _ = tx.send(FolderPreviewData {
                    validation_pending: false,
                    replace_existing: mode == FolderPreviewRequestMode::ValidateCached,
                    cache_source: source.filter(|_| should_cache && !retry_after_source_change),
                    retry_after_source_change,
                    cover_path,
                    validity,
                    appearance,
                    path,
                    rgba_data: std::sync::Arc::new(rgba_data),
                    width,
                    height,
                    premultiplied: true,
                });
                throttle_repaint(&ctx, &mut last_repaint);
            }

            crate::infrastructure::io_priority::reset_thread_priority();
            // _com dropped here — CoUninitialize() guaranteed by RAII
            // NOTE: Folder preview worker uses per-request set_thread_priority() based
            // on SSD detection. The reset at the end is the final cleanup. Future
            // improvement: use ThreadPriorityGuard here too, but requires refactoring
            // the per-request priority change pattern.
        })
    {
        log::error!(
            "[FolderPreview] Failed to spawn folder-preview-worker thread: {}",
            e
        );
    }
}

/// Outcome of folder preview composition.
///
/// Distinguishes cacheable "no media found" from temporary/stale-cover
/// placeholders that must not be persisted.
enum ComposeOutcome {
    /// Composed preview with real media content.
    Success((Vec<u8>, u32, u32)),
    /// Folder contains no media files — compose_empty() is the correct result.
    NoMedia,
    /// Media exists but is currently being written/downloaded (UnsafeToRead).
    /// A placeholder compose_empty() should be shown but NOT persisted to SQLite.
    MediaUnsafe,
    /// A pre-discovered cover path failed extraction. Do not cache the empty
    /// placeholder because the cover DB may be stale and will be revalidated.
    KnownCoverUnavailable,
    /// The request was invalidated (for example folder previews were switched
    /// off) before its cover image was extracted or stored.
    Cancelled,
}

/// PRIMARY: Find a media file inside the folder, extract its thumbnail via the
/// 5-stage pipeline, then compose with folder back/front layers.
#[allow(clippy::too_many_arguments)]
fn try_custom_compose(
    folder_path: &Path,
    cover_path: Option<&Path>,
    composer: &FolderComposer,
    disk_cache: &ThumbnailDiskCache,
    bucket_size: u32,
    priority: crate::infrastructure::io_priority::IOPriority,
    empty_deletions: &dashmap::DashMap<PathBuf, ()>,
    validity: &crate::domain::folder_preview_validity::FolderPreviewValidity,
) -> ComposeOutcome {
    let compose_start = Instant::now();

    // 1. Use the cover already discovered by the folder-cover pipeline when available.
    let using_known_cover = cover_path.is_some();
    let media_path = match cover_path {
        Some(path) => path.to_path_buf(),
        None => match crate::infrastructure::windows::find_folder_preview_item(folder_path) {
            Some(p) => p,
            None => return ComposeOutcome::NoMedia,
        },
    };

    let media_modified = std::fs::metadata(&media_path)
        .and_then(|metadata| metadata.modified())
        .ok();

    if let Some((content_rgba, content_w, content_h)) =
        try_cached_content_thumbnail(disk_cache, &media_path, media_modified, bucket_size)
    {
        return match composer.compose_for_size(&content_rgba, content_w, content_h, bucket_size) {
            Some(result) => {
                log::debug!(
                    "[FOLDER PREVIEW] Custom compose CACHE HIT {:?} via {:?} ({:.1}ms)",
                    folder_path.file_name().unwrap_or_default(),
                    media_path.file_name().unwrap_or_default(),
                    compose_start.elapsed().as_secs_f64() * 1000.0
                );
                ComposeOutcome::Success(result)
            }
            None => ComposeOutcome::NoMedia,
        };
    }

    // 2. Extract content thumbnail using the 5-stage hybrid pipeline.
    //    Use the _detailed variant so we can distinguish UnsafeToRead from
    //    real extraction failures — the former must NOT be cached to SQLite.
    //
    //    Extract at the largest persisted bucket regardless of the compose
    //    bucket: a scroll-time compose at 256 px used to persist a 256 px row,
    //    which the idle 512 px compose then rejected — forcing a second read of
    //    the cover media from the HDD/virtual drive on every scroll→idle pass.
    let extract_bucket = bucket_size.max(crate::ui::theme::MIN_GRID_THUMBNAIL_BUCKET);
    if !validity.is_current() {
        return ComposeOutcome::Cancelled;
    }
    let outcome =
        crate::workers::thumbnail::extraction::generate_thumbnail_hybrid_detailed_with_target(
            &media_path,
            priority,
            empty_deletions,
            Some(extract_bucket),
        );

    let (content_rgba, content_w, content_h) = match outcome {
        crate::workers::thumbnail::extraction::ThumbnailExtractionOutcome::Success(data) => {
            crate::infrastructure::io_trace::record_source_extract();
            data
        }
        crate::workers::thumbnail::extraction::ThumbnailExtractionOutcome::UnsafeToRead(reason) => {
            log::debug!(
                "[FOLDER PREVIEW] Media {:?} unsafe to read ({:?}), skipping cache",
                media_path.file_name().unwrap_or_default(),
                reason
            );
            return ComposeOutcome::MediaUnsafe;
        }
        crate::workers::thumbnail::extraction::ThumbnailExtractionOutcome::Failed => {
            log::debug!(
                "[FOLDER PREVIEW] Extraction failed for {:?}",
                media_path.file_name().unwrap_or_default(),
            );
            if using_known_cover {
                return ComposeOutcome::KnownCoverUnavailable;
            }
            return ComposeOutcome::NoMedia;
        }
        crate::workers::thumbnail::extraction::ThumbnailExtractionOutcome::Cancelled
        | crate::workers::thumbnail::extraction::ThumbnailExtractionOutcome::TransientFailure => {
            return ComposeOutcome::MediaUnsafe;
        }
    };

    // Extraction can take long; the switch may have been turned off meanwhile.
    if !validity.is_current() {
        return ComposeOutcome::Cancelled;
    }
    if let Err(err) = disk_cache.put(
        &media_path,
        media_modified.unwrap_or(UNIX_EPOCH),
        extract_bucket,
        &content_rgba,
        content_w,
        content_h,
    ) {
        log::debug!(
            "[FOLDER PREVIEW] Failed to cache cover thumbnail {:?}: {:?}",
            media_path.file_name().unwrap_or_default(),
            err
        );
    }

    // Only the compose copy is downscaled to the requested bucket.
    let (content_rgba, content_w, content_h) =
        resize_to_bucket(content_rgba, content_w, content_h, bucket_size);

    // 3. Compose: back → content → front
    match composer.compose_for_size(&content_rgba, content_w, content_h, bucket_size) {
        Some(result) => {
            log::debug!(
                "[FOLDER PREVIEW] Custom compose SUCCESS {:?} via {:?} ({:.1}ms)",
                folder_path.file_name().unwrap_or_default(),
                media_path.file_name().unwrap_or_default(),
                compose_start.elapsed().as_secs_f64() * 1000.0
            );
            ComposeOutcome::Success(result)
        }
        None => {
            log::debug!(
                "[FOLDER PREVIEW] Custom compose FAILED for {:?} (compose returned None)",
                folder_path.file_name().unwrap_or_default(),
            );
            ComposeOutcome::NoMedia
        }
    }
}

fn throttle_repaint(ctx: &egui::Context, last_repaint: &mut Instant) {
    if last_repaint.elapsed().as_millis() >= 33 {
        ctx.request_repaint();
        *last_repaint = Instant::now();
    } else {
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_preview_request_constructors_set_expected_mode() {
        let load = FolderPreviewRequest::new(PathBuf::from("folder"), 256, None);
        let recompose = FolderPreviewRequest::recompose_if_cache_miss(
            PathBuf::from("covered-folder"),
            512,
            Some(PathBuf::from("covered-folder/cover.jpg")),
        );

        assert_eq!(load.mode, FolderPreviewRequestMode::Load);
        assert_eq!(
            recompose.mode,
            FolderPreviewRequestMode::RecomposeIfCacheMiss
        );
        assert_eq!(recompose.path, PathBuf::from("covered-folder"));
        assert_eq!(
            recompose.cover_path,
            Some(PathBuf::from("covered-folder/cover.jpg"))
        );
    }
}
