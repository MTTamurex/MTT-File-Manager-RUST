//! Read only the saved thumbnail while a .ts file could still be TypeScript.

use super::{state_id, FileEntry, State, Status};
use crate::domain::thumbnail::{premultiply_rgba_in_place, ThumbnailData, DETAIL_PREVIEW_SIZE};
use crate::infrastructure::disk_cache::ThumbnailDiskCache;
use crate::workers::thumbnail::{worker::decode_cache_entry, ThumbnailPriority};
use eframe::egui;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::task::Poll;
use std::time::{Duration, UNIX_EPOCH};

#[cfg(test)]
mod tests;

#[derive(Clone)]
pub(super) struct Lookup {
    generation: usize,
    epoch: u64,
    result: Arc<OnceLock<Option<ThumbnailData>>>,
}

/// One lookup per selection, including misses. Once classified as video,
/// finish any pending lookup before letting the normal extractor take over.
pub(crate) fn poll_cached_thumbnail(
    ctx: &egui::Context,
    file: &FileEntry,
    cache: &Arc<ThumbnailDiskCache>,
    generation: usize,
    epoch: u64,
) -> Poll<Option<ThumbnailData>> {
    if cache.ts_thumbnail_is_stale(&file.path) {
        // A watched replacement needs a new extraction after classification.
        return Poll::Ready(None);
    }
    ctx.data_mut(|data| {
        let Some(mut state) = data
            .get_temp::<State>(state_id())
            .filter(|s| s.matches(file))
        else {
            return Poll::Ready(None);
        };
        if let Some(lookup) = state
            .thumbnail
            .as_ref()
            .filter(|lookup| lookup.generation == generation && lookup.epoch == epoch)
        {
            let Some(result) = lookup.result.get().cloned() else {
                return Poll::Pending;
            };
            // Once queued for upload the regular cache owns the pixels. Do
            // not keep a second copy alive through eviction or regeneration.
            if result.is_some() {
                state.thumbnail = None;
                data.insert_temp(state_id(), state);
            }
            return Poll::Ready(result);
        }
        if !matches!(state.status, Status::Loading | Status::Unavailable) || file.modified == 0 {
            return Poll::Ready(None);
        }

        let result = Arc::new(OnceLock::new());
        let pending = Arc::downgrade(&result);
        state.thumbnail = Some(Lookup {
            generation,
            epoch,
            result,
        });
        data.insert_temp(state_id(), state);

        let cache = Arc::clone(cache);
        let ctx = ctx.clone();
        let path = file.path.clone();
        let modified = file.modified;
        rayon::spawn(move || {
            let Some(result) = pending.upgrade() else {
                return;
            };
            // An uncaught panic in a detached Rayon task aborts the process.
            let image = catch_unwind(AssertUnwindSafe(|| {
                read_thumbnail(&cache, path, modified, generation, epoch)
            }))
            .unwrap_or(None);
            let _ = result.set(image);
            ctx.request_repaint();
        });
        Poll::Pending
    })
}

fn read_thumbnail(
    cache: &ThumbnailDiskCache,
    path: PathBuf,
    modified: u64,
    generation: usize,
    epoch: u64,
) -> Option<ThumbnailData> {
    // Require an exact modification time before the signature is known.
    let modified = UNIX_EPOCH.checked_add(Duration::from_secs(modified))?;
    let entry = cache.get(&path, modified)?;
    let (mut pixels, width, height) = decode_cache_entry(entry, DETAIL_PREVIEW_SIZE)?;
    premultiply_rgba_in_place(Arc::make_mut(&mut pixels).as_mut_slice());
    crate::infrastructure::io_trace::record_ts_sniff_skipped_by_cache();
    Some(ThumbnailData {
        path,
        image_data: pixels,
        width,
        height,
        requested_bucket: DETAIL_PREVIEW_SIZE,
        generation,
        request_epoch: epoch,
        priority: ThumbnailPriority::Interactive,
        not_found: false,
        premultiplied: true,
    })
}
