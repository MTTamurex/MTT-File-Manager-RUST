//! Compose from the same thumbnail the file grid uses, tracking its version.
use super::content_thumbnail_cache::try_cached_content_thumbnail;
use crate::domain::folder_appearance::FolderPreviewStyle;
use crate::domain::folder_preview_validity::FolderPreviewValidity;
use crate::infrastructure::disk_cache::{
    FolderPreviewSource, ThumbnailDiskCache, ThumbnailExtraction, ThumbnailSource,
};
use crate::infrastructure::folder_compose::FolderComposer;
use crate::infrastructure::io_priority::IOPriority;
use crate::workers::thumbnail::extraction::{
    generate_thumbnail_hybrid_cancellable, ThumbnailExtractionOutcome,
};
use crate::workers::thumbnail::processing::resize::SizedRgba;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub(super) struct Cover<'a> {
    path: &'a Path,
    source: ThumbnailSource,
    extraction: ThumbnailExtraction,
}

/// Subscribe before the metadata read. A first thumbnail can arrive while a
/// removable drive is inaccessible, before there is any preview row in SQLite.
pub(super) fn capture_source<'a>(
    folder: &Path,
    cover: Option<&'a Path>,
    disk_cache: &ThumbnailDiskCache,
    validity: &FolderPreviewValidity,
) -> Option<(FolderPreviewSource, Option<Cover<'a>>)> {
    let extraction = cover.map(|path| disk_cache.begin_cover_extraction(path, validity.clone()));
    let Some((mut source, metadata)) =
        FolderPreviewSource::capture_with_cover_metadata(folder, cover)
    else {
        if let (Some(path), Some(job)) = (cover, extraction) {
            disk_cache.wait_for_cover_thumbnail(folder, path, &job);
        }
        return None;
    };
    let cover = match (cover, extraction, metadata) {
        (Some(path), Some(extraction), Some(metadata)) => {
            source.cover_hash = disk_cache.folder_cover_version(folder, path);
            Some(Cover {
                path,
                source: metadata,
                extraction,
            })
        }
        _ => None,
    };
    Some((source, cover))
}

pub(super) enum ComposeOutcome {
    Success(SizedRgba, Option<[u8; 32]>),
    /// Only a folder with no media can persist an empty composition.
    NoMedia,
    Unavailable {
        retry: bool,
    },
    Cancelled,
    /// A concurrent thumbnail write or removal superseded this extraction.
    Superseded,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn try_custom_compose(
    folder: &Path,
    cover: Option<Cover<'_>>,
    composer: &FolderComposer,
    style: FolderPreviewStyle,
    disk_cache: &ThumbnailDiskCache,
    bucket_size: u32,
    priority: IOPriority,
    empty_deletions: &dashmap::DashMap<PathBuf, ()>,
    validity: &FolderPreviewValidity,
) -> ComposeOutcome {
    let start = Instant::now();
    // The caller already resolved the cover before capturing the source.
    let Some(Cover {
        path: cover,
        source,
        extraction,
    }) = cover
    else {
        return ComposeOutcome::NoMedia;
    };
    let cached = try_cached_content_thumbnail(disk_cache, cover, source, bucket_size);
    let ((pixels, width, height), hash) = if let Some((image, hash)) = cached {
        if !disk_cache.observe_cover_thumbnail(folder, cover, hash, &extraction) {
            return ComposeOutcome::Superseded;
        }
        (image, Some(hash))
    } else {
        // Persist the full-size thumbnail even during scrolling so the idle
        // preview does not have to read the source again.
        let extract_bucket = bucket_size.max(crate::ui::theme::MIN_GRID_THUMBNAIL_BUCKET);
        let outcome = generate_thumbnail_hybrid_cancellable(
            cover,
            priority,
            empty_deletions,
            Some(extract_bucket),
            &|| !validity.is_current() || !extraction.is_current(),
        );
        if !validity.is_current() {
            return ComposeOutcome::Cancelled;
        }
        let ThumbnailExtractionOutcome::Success((pixels, width, height)) = outcome else {
            // During a download the empty folder is temporary. Its first real
            // thumbnail must wake the UI even without a persisted preview.
            if !disk_cache.wait_for_cover_thumbnail(folder, cover, &extraction) {
                return ComposeOutcome::Superseded;
            }
            // A grid of folders may never request the raw file thumbnail.
            // Give transient source failures a bounded retry of their own.
            let transient = matches!(
                outcome,
                ThumbnailExtractionOutcome::UnsafeToRead(_)
                    | ThumbnailExtractionOutcome::TransientFailure
            );
            return ComposeOutcome::Unavailable {
                retry: transient && disk_cache.retry_waiting_cover(cover, source),
            };
        };
        crate::infrastructure::io_trace::record_source_extract();
        let hash = match disk_cache.put_versioned(
            cover,
            source,
            extract_bucket,
            &pixels,
            [width, height],
            Some(&extraction),
        ) {
            Ok(Some(hash)) => Some(hash),
            Ok(None) => return ComposeOutcome::Superseded,
            Err(err) => {
                log::debug!("[FOLDER PREVIEW] Failed to cache cover thumbnail: {err}");
                if !disk_cache.wait_for_cover_thumbnail(folder, cover, &extraction) {
                    return ComposeOutcome::Superseded;
                }
                None
            }
        };
        // The composer scales straight to the visible cover area, including
        // for the smaller scroll bucket. Retain the original aspect ratio.
        ((pixels, width, height), hash)
    };

    if !validity.is_current() {
        return ComposeOutcome::Cancelled;
    }
    let Some(result) = composer.compose_preview(&pixels, [width, height], bucket_size, style)
    else {
        return ComposeOutcome::Unavailable { retry: false };
    };
    log::debug!(
        "[FOLDER PREVIEW] Composed in {:.1}ms",
        start.elapsed().as_secs_f64() * 1000.0
    );
    ComposeOutcome::Success(result, hash)
}
