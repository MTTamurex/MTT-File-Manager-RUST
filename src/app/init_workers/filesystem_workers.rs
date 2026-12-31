use crate::app::folder_size_state::{FolderContentSummary, FolderSizeMessage, FolderSizeRequest};
use crate::infrastructure::app_state_db::AppStateDb;
use crate::infrastructure::disk_cache::ThumbnailDiskCache;
use crate::infrastructure::global_search::FolderSizeClient;
use eframe::egui;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use super::folder_size_service::{self, ErrorKind};

/// Payload for the disk-cache invalidation channel.
/// When `force` is `true` the existence guard is skipped — used for
/// app-initiated deletes where the Shell hasn't finished yet.
pub struct CacheInvalidationEntry {
    pub path: PathBuf,
    pub force: bool,
    /// Keep folder-cover metadata intact when only visual disk caches are stale.
    pub preserve_folder_cover_metadata: bool,
    /// If `Some`, this is a rename operation: the disk-cache row for `path`
    /// should be moved to `rename_to` rather than deleted.
    pub rename_to: Option<PathBuf>,
}

fn merge_cache_invalidation_entries(
    entries: Vec<CacheInvalidationEntry>,
) -> Vec<CacheInvalidationEntry> {
    let mut merged = Vec::<Option<CacheInvalidationEntry>>::with_capacity(entries.len());
    let mut indexes = std::collections::HashMap::<PathBuf, usize>::with_capacity(entries.len());

    for mut entry in entries {
        // After a rename, another operation on the destination refers to
        // its new occupant. It cannot merge into an earlier operation.
        if let Some(destination) = &entry.rename_to {
            indexes.remove(destination);
        }
        if let Some(&index) = indexes.get(&entry.path) {
            let current = merged[index].as_mut().expect("indexed invalidation");
            if !entry.force && entry.rename_to.is_none() {
                // A watcher event must neither erase nor reorder a queued rename.
                current.preserve_folder_cover_metadata &= entry.preserve_folder_cover_metadata;
                continue;
            }
            // Keep the latest explicit operation at its actual position. A
            // different source may have replaced the same cover in between.
            entry.force |= current.force;
            entry.preserve_folder_cover_metadata &= current.preserve_folder_cover_metadata;
            merged[index] = None;
        }
        indexes.insert(entry.path.clone(), merged.len());
        merged.push(Some(entry));
    }

    merged.into_iter().flatten().collect()
}

fn should_skip_exists_guard(path: &std::path::Path) -> bool {
    crate::infrastructure::onedrive::is_cloud_sync_path(path)
        || crate::infrastructure::io_priority::is_network_or_virtual(path)
}

fn is_cloud_sync_folder_size_service_lookup_error(
    folder_path: &std::path::Path,
    message: &str,
) -> bool {
    if !crate::infrastructure::onedrive::is_cloud_sync_path(folder_path) {
        return false;
    }

    let lower = message.to_ascii_lowercase();
    lower.contains("path not found in index") || lower.contains("invalid path")
}

fn query_cloud_sync_folder_size_with_timeout(
    folder_path: &std::path::Path,
    cancel: &Arc<AtomicBool>,
) -> Result<crate::infrastructure::windows::folder_size::FolderScanResult, String> {
    fn walk_directory(
        path: &std::path::Path,
        cancel: &Arc<AtomicBool>,
        depth: usize,
    ) -> Result<crate::infrastructure::windows::folder_size::FolderScanResult, String> {
        if cancel.load(Ordering::Acquire) {
            return Err("cancelled".to_string());
        }
        if depth > 256 {
            return Err("cloud-sync folder-size recursion depth exceeded".to_string());
        }

        match crate::infrastructure::onedrive::onedrive_read_directory(path) {
            crate::infrastructure::onedrive::IoTimeoutResult::Ok(entries) => {
                let mut totals =
                    crate::infrastructure::windows::folder_size::FolderScanResult::default();
                for (name, attrs, size, _modified, _created) in entries {
                    if cancel.load(Ordering::Acquire) {
                        return Err("cancelled".to_string());
                    }

                    let child_path = path.join(name);
                    let is_dir = (attrs & 0x10) != 0;
                    if is_dir {
                        totals.folder_count = totals.folder_count.saturating_add(1);
                        let child_totals = walk_directory(&child_path, cancel, depth + 1)?;
                        totals.total_size =
                            totals.total_size.saturating_add(child_totals.total_size);
                        totals.file_count =
                            totals.file_count.saturating_add(child_totals.file_count);
                        totals.folder_count = totals
                            .folder_count
                            .saturating_add(child_totals.folder_count);
                    } else {
                        totals.total_size = totals.total_size.saturating_add(size);
                        totals.file_count = totals.file_count.saturating_add(1);
                    }
                }
                Ok(totals)
            }
            crate::infrastructure::onedrive::IoTimeoutResult::Timeout => {
                Err("onedrive directory enumeration timeout".to_string())
            }
            crate::infrastructure::onedrive::IoTimeoutResult::Err(kind) => {
                Err(format!("onedrive directory enumeration failed: {:?}", kind))
            }
        }
    }

    walk_directory(folder_path, cancel, 0)
}

pub(in crate::app) fn spawn_disk_cache_invalidation_worker(
    disk_cache: Arc<ThumbnailDiskCache>,
    app_state_db: Arc<AppStateDb>,
    ctx: egui::Context,
) -> mpsc::Sender<Vec<CacheInvalidationEntry>> {
    let (disk_cache_invalidation_tx, disk_cache_invalidation_rx) =
        mpsc::channel::<Vec<CacheInvalidationEntry>>();
    let disk_cache_for_invalidation = disk_cache.clone();
    let app_state_for_invalidation = app_state_db.clone();
    if let Err(e) = std::thread::Builder::new()
        .name("disk-cache-invalidation".into())
        .spawn(move || {
            while let Ok(mut entries) = disk_cache_invalidation_rx.recv() {
                while let Ok(mut more) = disk_cache_invalidation_rx.try_recv() {
                    entries.append(&mut more);
                }

                let entries = merge_cache_invalidation_entries(entries);
                let mut skipped_existing_files = 0usize;

                for entry in entries {
                    // Run before a rename can migrate obsolete pixels.
                    match disk_cache_for_invalidation.retire_stale_ts_thumbnail(&entry.path) {
                        Ok(true) => ctx.request_repaint(),
                        Ok(false) => {}
                        Err(error) => log::debug!("[Cache] TS thumbnail invalidation failed: {error}"),
                    }
                    if let Some(new_path) = entry.rename_to {
                        // Rename: migrate the disk-cache row to the new path
                        // so thumbnails survive rename without re-extraction.
                        disk_cache_for_invalidation
                            .rename_cache_entry(&entry.path, &new_path);
                        if disk_cache_for_invalidation.has_changed_covers() {
                            ctx.request_repaint();
                        }
                    } else if entry.force {
                        // App-initiated delete/refresh: unconditionally remove
                        // all cache rows. The Shell may not have finished yet,
                        // so `fast_path_exists` would give a false positive.
                        disk_cache_for_invalidation.remove_cache_for_path(&entry.path);
                        if !entry.preserve_folder_cover_metadata {
                            app_state_for_invalidation.remove_covers_for_path(&entry.path);
                        }
                    } else if should_skip_exists_guard(entry.path.as_path()) {
                        // BUG FIX: On virtual/network drives we cannot probe
                        // existence safely (GetFileAttributesW can block
                        // indefinitely).  Previously this called
                        // remove_cache_for_path which does
                        //   DELETE FROM thumbnails WHERE path LIKE 'folder\%'
                        // wiping ALL child thumbnails recursively — even though
                        // the invalidation was triggered by a benign cover
                        // worker update, consistency probe, or watcher event.
                        //
                        // Fix: only clear folder visual caches (cover/preview).
                        // Individual file thumbnails are preserved.  True orphans
                        // will be cleaned up by the incremental GC.
                        disk_cache_for_invalidation.remove_folder_preview_cache(&entry.path);
                        if !entry.preserve_folder_cover_metadata {
                            app_state_for_invalidation.remove_folder_cover(&entry.path);
                        }
                        log::debug!(
                            "[CACHE-INVALIDATION] Virtual/network path, cleared folder visual cache only (thumbnails preserved): {:?}",
                            entry.path.file_name().unwrap_or_default()
                        );
                    } else if crate::infrastructure::onedrive::fast_path_exists(entry.path.as_path()) {
                        if !crate::infrastructure::onedrive::fast_is_dir(entry.path.as_path()) {
                            skipped_existing_files += 1;
                            continue;
                        }

                        // Guard: if the path still exists on disk, the DELETE
                        // event was transient (common on FUSE/WinFsp drivers
                        // like Cryptomator that emit DELETE+CREATE during
                        // internal refresh). Keep thumbnail rows intact to avoid
                        // permanent thumbnail loss, but still clear folder visual
                        // caches (cover/preview) so stale UI can refresh.
                        disk_cache_for_invalidation.remove_folder_preview_cache(&entry.path);
                        if !entry.preserve_folder_cover_metadata {
                            app_state_for_invalidation.remove_folder_cover(&entry.path);
                        }
                        log::debug!(
                            "[CACHE-INVALIDATION] Path exists, invalidated folder visual cache only: {:?}",
                            entry.path.file_name().unwrap_or_default()
                        );
                    } else {
                        disk_cache_for_invalidation.remove_cache_for_path(&entry.path);
                        if !entry.preserve_folder_cover_metadata {
                            app_state_for_invalidation.remove_covers_for_path(&entry.path);
                        }
                    }
                }

                if skipped_existing_files > 0 {
                    log::debug!(
                        "[CACHE-INVALIDATION] Skipped {} existing file invalidation(s)",
                        skipped_existing_files
                    );
                }
            }
        })
    {
        log::error!("[CACHE-INVALIDATION] Failed to spawn worker thread: {e}. Cache invalidation disabled.");
    }
    disk_cache_invalidation_tx
}

pub(in crate::app) fn spawn_folder_preview_workers(
    ctx: &egui::Context,
    disk_cache: Arc<ThumbnailDiskCache>,
    folder_composer: Option<Arc<crate::infrastructure::folder_compose::FolderComposer>>,
    trace: Arc<crate::workers::folder_preview_worker::FolderPreviewTraceCounters>,
) -> (
    crossbeam_channel::Sender<crate::workers::folder_preview_worker::FolderPreviewRequest>,
    mpsc::Receiver<crate::workers::folder_preview_worker::FolderPreviewData>,
) {
    // M-18: crossbeam Receiver is Clone + Send + Sync — workers share it directly
    // without the Arc<Mutex<>> serialisation bottleneck.
    // Bounded(128): inherent backpressure prevents unbounded growth during rapid
    // navigation — preview is best-effort so dropping overflow is safe.
    let (folder_preview_tx, folder_preview_rx) = crossbeam_channel::bounded::<
        crate::workers::folder_preview_worker::FolderPreviewRequest,
    >(128);
    let (folder_preview_res_tx, folder_preview_res_rx) = mpsc::channel();
    let (source_tx, source_rx) = crossbeam_channel::bounded(128);

    // When the folder composer failed to initialise, folder preview is disabled:
    // return the channels so callers keep the same contract, but spawn no worker.
    // Requests then fill the bounded queue and are dropped as best-effort.
    let Some(folder_composer) = folder_composer else {
        log::warn!("[FolderPreview] Composer unavailable — folder preview disabled");
        return (folder_preview_tx, folder_preview_res_rx);
    };
    crate::ui::folder_appearance::remember_original(ctx, &folder_composer);

    {
        use crate::workers::folder_preview_worker::{
            spawn_folder_preview_cache_worker, spawn_folder_preview_worker,
        };
        // Cache hits now prepare the upload pixels too. Match the file
        // thumbnail decode limit (up to four), without adding source I/O.
        let cpu_count = crate::workers::thumbnail::available_cpu_count();
        let worker_count =
            crate::workers::thumbnail::compute_thumbnail_worker_count(cpu_count).max(2);
        for _ in 0..worker_count {
            spawn_folder_preview_cache_worker(
                folder_preview_rx.clone(),
                source_tx.clone(),
                folder_preview_res_tx.clone(),
                ctx.clone(),
                disk_cache.clone(),
            );
        }
        // This pool handles source validation and cold composition only;
        // cached artwork is never queued behind its filesystem operations. Sizing
        // mirrors the thumbnail workers but never below 2, so compose work stays
        // concurrent while keeping the committed stack footprint low (each OS
        // thread commits ~1 MB by default).
        log::info!(
            "[FolderPreview] worker_count={} cpu_count={}",
            worker_count,
            cpu_count
        );
        for _ in 0..worker_count {
            spawn_folder_preview_worker(
                source_rx.clone(),
                folder_preview_res_tx.clone(),
                ctx.clone(),
                disk_cache.clone(),
                folder_composer.clone(),
                trace.clone(),
            );
        }
    }

    (folder_preview_tx, folder_preview_res_rx)
}

fn prepare_folder_size_request(
    cancel: &AtomicBool,
    latest_request_id: &AtomicU64,
    request_id: u64,
) -> bool {
    cancel.store(false, std::sync::atomic::Ordering::Release);
    latest_request_id.load(std::sync::atomic::Ordering::Acquire) == request_id
}

pub(in crate::app) fn spawn_folder_size_worker(
    ctx: &egui::Context,
    delete_activity: Arc<crate::infrastructure::delete_engine::activity::DeleteActivity>,
) -> (
    mpsc::Sender<FolderSizeRequest>,
    mpsc::Receiver<FolderSizeMessage>,
    Arc<AtomicBool>,
    Arc<AtomicU64>,
) {
    let (folder_size_req_tx, folder_size_req_rx) = mpsc::channel::<FolderSizeRequest>();
    let (folder_size_res_tx, folder_size_res_rx) = mpsc::channel::<FolderSizeMessage>();
    let folder_size_ctx = ctx.clone();
    let folder_size_cancel = Arc::new(AtomicBool::new(false));
    let folder_size_cancel_worker = folder_size_cancel.clone();
    let latest_request_id = Arc::new(AtomicU64::new(0));
    let latest_request_id_worker = latest_request_id.clone();

    std::thread::spawn(move || {
        let client = FolderSizeClient::default();
        while let Some(request) = folder_size_service::next_job(&client, &folder_size_req_rx) {
            let mut latest_request = request;
            while let Ok(newer_request) = folder_size_req_rx.try_recv() {
                let _ = folder_size_res_tx.send(FolderSizeMessage::Cancelled {
                    folder_path: latest_request.folder_path,
                    request_epoch: latest_request.request_epoch,
                    request_id: latest_request.request_id,
                });
                latest_request = newer_request;
            }
            let FolderSizeRequest {
                folder_path,
                request_epoch,
                request_id,
                preview_deadline,
                queued_at,
            } = latest_request;
            if !prepare_folder_size_request(
                &folder_size_cancel_worker,
                &latest_request_id_worker,
                request_id,
            ) {
                let _ = folder_size_res_tx.send(FolderSizeMessage::Cancelled {
                    folder_path,
                    request_epoch,
                    request_id,
                });
                folder_size_ctx.request_repaint();
                continue;
            }

            let Some(_scan) = delete_activity.scan(&folder_path, &folder_size_cancel_worker) else {
                let _ = folder_size_res_tx.send(FolderSizeMessage::Cancelled {
                    folder_path,
                    request_epoch,
                    request_id,
                });
                folder_size_ctx.request_repaint();
                continue;
            };

            super::folder_size_diagnostics::panel_started(
                &folder_path,
                request_id,
                queued_at,
                preview_deadline.is_some(),
            );
            // A speculative preview never starts a local/cloud scan, consumes
            // the normal retry budget or postpones the authoritative refresh.
            let indexed = is_indexed_ntfs_volume(&folder_path);
            if let Some(deadline) = preview_deadline {
                let result = indexed.then(|| {
                    folder_size_service::query_until_cancelled(
                        &client,
                        &folder_path,
                        || {
                            Instant::now() >= deadline
                                || folder_size_cancel_worker
                                    .load(std::sync::atomic::Ordering::Acquire)
                        },
                        std::time::Duration::ZERO,
                        request_id,
                    )
                });
                let message = match result {
                    Some(Ok((size, files, folders))) => FolderSizeMessage::Complete {
                        folder_path,
                        request_epoch,
                        request_id,
                        summary: FolderContentSummary::complete(size, files, folders),
                    },
                    _ => FolderSizeMessage::Cancelled {
                        folder_path,
                        request_epoch,
                        request_id,
                    },
                };
                let _ = folder_size_res_tx.send(message);
                folder_size_ctx.request_repaint();
                continue;
            }
            // NTFS fast path: use the service's indexed subtree total.
            if indexed {
                let outcome = super::folder_size_indexing::query(
                    &folder_path,
                    &folder_size_cancel_worker,
                    |path, cancel| {
                        folder_size_service::query_with_retry(
                            &client,
                            path,
                            cancel,
                            folder_size_service::RETRY_BUDGET,
                            request_id,
                        )
                    },
                );
                folder_size_service::volume_pauses().record(&folder_path, &outcome, Instant::now());
                match outcome {
                    Ok((total_size, file_count, folder_count)) => {
                        log::info!(
                            "[FOLDER-SIZE] IPC complete path={} total_gb={:.2} files={} folders={}",
                            folder_path.display(),
                            total_size as f64 / 1_073_741_824.0,
                            file_count,
                            folder_count,
                        );
                        let _ = folder_size_res_tx.send(FolderSizeMessage::Complete {
                            folder_path: folder_path.clone(),
                            summary: FolderContentSummary::complete(
                                total_size,
                                file_count,
                                folder_count,
                            ),
                            request_epoch,
                            request_id,
                        });
                        folder_size_ctx.request_repaint();
                        continue;
                    }
                    Err(e) if e == super::folder_size_indexing::USE_LOCAL_SCAN => {
                        // The index cannot serve this drive: local scan below.
                    }
                    Err(e) => {
                        if e == "cancelled" {
                            let _ = folder_size_res_tx.send(FolderSizeMessage::Cancelled {
                                folder_path,
                                request_epoch,
                                request_id,
                            });
                            folder_size_ctx.request_repaint();
                            continue;
                        }

                        if is_cloud_sync_folder_size_service_lookup_error(&folder_path, &e) {
                            match query_cloud_sync_folder_size_with_timeout(
                                &folder_path,
                                &folder_size_cancel_worker,
                            ) {
                                Ok(result) => {
                                    log::info!(
                                        "[FOLDER-SIZE] Cloud sync fallback complete path={} total_gb={:.2} files={} folders={}",
                                        folder_path.display(),
                                        result.total_size as f64 / 1_073_741_824.0,
                                        result.file_count,
                                        result.folder_count,
                                    );
                                    let _ = folder_size_res_tx.send(FolderSizeMessage::Complete {
                                        folder_path: folder_path.clone(),
                                        summary: FolderContentSummary::complete(
                                            result.total_size,
                                            result.file_count,
                                            result.folder_count,
                                        ),
                                        request_epoch,
                                        request_id,
                                    });
                                    folder_size_ctx.request_repaint();
                                    continue;
                                }
                                Err(fallback_error) if fallback_error == "cancelled" => {
                                    let _ = folder_size_res_tx.send(FolderSizeMessage::Cancelled {
                                        folder_path,
                                        request_epoch,
                                        request_id,
                                    });
                                    folder_size_ctx.request_repaint();
                                    continue;
                                }
                                Err(fallback_error) => {
                                    log::warn!(
                                        "[FOLDER-SIZE] Cloud sync fallback failed path={} reason={}",
                                        folder_path.display(),
                                        fallback_error,
                                    );
                                }
                            }
                        }

                        // NTFS should be served by the indexed path. Avoid
                        // regressing to a recursive local scan here.
                        log::warn!(
                            "[FOLDER-SIZE] IPC failed kind={} path={}",
                            ErrorKind::of(&e).label(),
                            folder_path.display(),
                        );
                        let _ = folder_size_res_tx.send(FolderSizeMessage::Failed {
                            folder_path,
                            request_epoch,
                            request_id,
                            retry_soon: ErrorKind::of(&e).is_temporary(),
                        });
                        folder_size_ctx.request_repaint();
                        continue;
                    }
                }
            }

            // Non-NTFS fallback: local recursive scan.
            let priority = if crate::infrastructure::io_priority::background_io_useful(&folder_path)
            {
                crate::infrastructure::io_priority::IOPriority::Background
            } else {
                crate::infrastructure::io_priority::IOPriority::Prefetch
            };
            crate::infrastructure::io_priority::set_thread_priority(priority);

            let cancel_ref = folder_size_cancel_worker.clone();
            let res_tx = folder_size_res_tx.clone();
            let path_clone = folder_path.clone();
            let ctx_clone = folder_size_ctx.clone();
            let progress_epoch = request_epoch;
            let progress_request_id = request_id;

            let walk_start = std::time::Instant::now();
            let result =
                crate::infrastructure::windows::folder_size::calculate_folder_size_parallel(
                    &folder_path,
                    &cancel_ref,
                    move |partial_size| {
                        let _ = res_tx.send(FolderSizeMessage::Progress {
                            folder_path: path_clone.clone(),
                            summary: FolderContentSummary::size_only(partial_size),
                            request_epoch: progress_epoch,
                            request_id: progress_request_id,
                        });
                        ctx_clone.request_repaint();
                    },
                );
            let walk_ms = walk_start.elapsed().as_millis() as u64;
            crate::infrastructure::io_trace::record_folder_size_walk(walk_ms);

            match result {
                Some(result) => {
                    log::info!(
                        "[FOLDER-SIZE] Fallback complete path={} total_gb={:.2} files={} folders={} took_ms={}",
                        folder_path.display(),
                        result.total_size as f64 / 1_073_741_824.0,
                        result.file_count,
                        result.folder_count,
                        walk_ms,
                    );
                    let _ = folder_size_res_tx.send(FolderSizeMessage::Complete {
                        folder_path,
                        summary: FolderContentSummary::complete(
                            result.total_size,
                            result.file_count,
                            result.folder_count,
                        ),
                        request_epoch,
                        request_id,
                    });
                }
                None => {
                    log::info!(
                        "[FOLDER-SIZE] Fallback cancelled path={}",
                        folder_path.display(),
                    );
                    let _ = folder_size_res_tx.send(FolderSizeMessage::Cancelled {
                        folder_path,
                        request_epoch,
                        request_id,
                    });
                }
            }
            folder_size_ctx.request_repaint();
            crate::infrastructure::io_priority::reset_thread_priority();
        }
    });

    (
        folder_size_req_tx,
        folder_size_res_rx,
        folder_size_cancel,
        latest_request_id,
    )
}

/// Spawns a batch worker for list-view folder sizes.
///
/// Uses the NTFS service fast path when available, falling back to
/// `FindFirstFileExW` only for non-NTFS volumes. Each job has its own cancel
/// flag so a timeout cannot interrupt the next folder in the queue.
pub(in crate::app) fn spawn_folder_size_batch_worker(
    ctx: &egui::Context,
    delete_activity: Arc<crate::infrastructure::delete_engine::activity::DeleteActivity>,
) -> (
    mpsc::Sender<crate::app::folder_size_state::BatchSizeRequest>,
    mpsc::Receiver<crate::app::folder_size_state::BatchSizeResult>,
    Arc<AtomicU64>,
) {
    use crate::app::folder_size_state::{BatchSizeRequest, BatchSizeResult};

    let (batch_tx, batch_rx) = mpsc::channel::<BatchSizeRequest>();
    let (res_tx, res_rx) = mpsc::channel::<BatchSizeResult>();
    let ctx = ctx.clone();
    let generation = Arc::new(AtomicU64::new(0));
    let generation_worker = Arc::clone(&generation);

    if let Err(e) = std::thread::Builder::new()
        .name("folder-size-batch".into())
        .spawn(move || {
            let client = FolderSizeClient::default();
            let queue = super::folder_size_batch::Queue::new(
                batch_rx, &res_tx, &generation_worker, &delete_activity, &ctx, &client,
            );
            // The queue publishes confirmed siblings together. Isolated jobs,
            // local scans and unresolved slots keep their individual policy.
            for ((path, req_gen, req_epoch, job), indexed) in queue {
                let cancel_worker = job.cancel;
                if req_gen != generation_worker.load(Ordering::Acquire) {
                    continue;
                }
                let Some(_scan) = delete_activity.scan(&path, &cancel_worker) else {
                    let _ = res_tx.send(BatchSizeResult {
                        folder_path: path,
                        summary: None,
                        complete: true,
                        cancelled: true,
                        service_failure: false,
                        request_epoch: req_epoch,
                        request_generation: req_gen,
                    });
                    ctx.request_repaint();
                    continue;
                };
                let cancellation_path = path.clone();
                let mut acknowledge_cancel = super::batch_size_cancellation::BatchSizeCancellation {
                    acknowledged: false,
                    sender: &res_tx,
                    path: &cancellation_path,
                    cancel: &cancel_worker,
                    generation: &generation_worker,
                    request_generation: req_gen,
                    request_epoch: req_epoch,
                    ctx: &ctx,
                };
                if !crate::infrastructure::folder_size_policy::sizes_available(&path) {
                    cancel_worker.store(true, Ordering::Release);
                }
                if cancel_worker.load(Ordering::Acquire) {
                    continue;
                }

                // NTFS fast path: use the service index instead of local recursion.
                if indexed && !crate::infrastructure::indexing_drives::is_disabled_for_path(&path) {
                    // While the service cannot answer for this volume, its
                    // folders fail at once instead of each waiting out the
                    // retry budget; one folder per pause asks again.
                    let budget = folder_size_service::volume_pauses().budget(&path, Instant::now());
                    let outcome = match budget {
                        Some(budget) => {
                            let outcome = super::folder_size_indexing::query(
                                &path,
                                &cancel_worker,
                                |path, cancel| {
                                    folder_size_service::query_with_retry(&client, path, cancel, budget, 0)
                                },
                            );
                            folder_size_service::volume_pauses().record(
                                &path,
                                &outcome,
                                Instant::now(),
                            );
                            outcome
                        }
                        None => Err(folder_size_service::VOLUME_PAUSED.to_string()),
                    };
                    match outcome {
                        Ok((total_size, file_count, folder_count)) => {
                            acknowledge_cancel.acknowledged = true;
                            let _ = res_tx.send(BatchSizeResult {
                                folder_path: path,
                                summary: Some(FolderContentSummary::complete(
                                    total_size,
                                    file_count,
                                    folder_count,
                                )),
                                complete: true,
                                cancelled: false,
                                service_failure: false,
                                request_epoch: req_epoch,
                                request_generation: req_gen,
                            });
                            ctx.request_repaint();
                            continue;
                        }
                        Err(error) if error == "cancelled" => {
                            continue;
                        }
                        Err(error) if error == super::folder_size_indexing::USE_LOCAL_SCAN => {
                            // The index cannot serve this drive: local scan below.
                        }
                        Err(error) => {
                            if is_cloud_sync_folder_size_service_lookup_error(&path, &error) {
                                match query_cloud_sync_folder_size_with_timeout(&path, &cancel_worker)
                                {
                                    Ok(result) => {
                                        acknowledge_cancel.acknowledged = true;
                                        let _ = res_tx.send(BatchSizeResult {
                                            folder_path: path,
                                            summary: Some(FolderContentSummary::complete(
                                                result.total_size,
                                                result.file_count,
                                                result.folder_count,
                                            )),
                                            complete: true,
                                            cancelled: false,
                                            service_failure: false,
                                            request_epoch: req_epoch,
                                            request_generation: req_gen,
                                        });
                                        ctx.request_repaint();
                                        continue;
                                    }
                                    Err(fallback_error) if fallback_error == "cancelled" => {
                                        continue;
                                    }
                                    Err(fallback_error) => {
                                        log::warn!(
                                            "[FOLDER-SIZE] Batch cloud sync fallback failed path={} reason={}",
                                            path.display(),
                                            fallback_error,
                                        );
                                    }
                                }
                            }

                            let kind = ErrorKind::of(&error);
                            if kind != ErrorKind::VolumePaused {
                                log::warn!(
                                    "[FOLDER-SIZE] Batch IPC failed kind={} path={}",
                                    kind.label(),
                                    path.display(),
                                );
                            }
                            acknowledge_cancel.acknowledged = true;
                            let _ = res_tx.send(BatchSizeResult {
                                folder_path: path,
                                summary: None,
                                complete: true,
                                cancelled: false,
                                service_failure: kind.is_service_state(),
                                request_epoch: req_epoch,
                                request_generation: req_gen,
                            });
                            ctx.request_repaint();
                            continue;
                        }
                    }
                }

                // Re-check cancel/generation before starting a potentially slow scan.
                if cancel_worker.load(Ordering::Acquire)
                    || req_gen != generation_worker.load(Ordering::Acquire)
                {
                    continue;
                }

                // Slow path: FindFirstFileExW parallel scan.
                let priority =
                    if crate::infrastructure::io_priority::background_io_useful(&path) {
                        crate::infrastructure::io_priority::IOPriority::Background
                    } else {
                        crate::infrastructure::io_priority::IOPriority::Prefetch
                    };
                crate::infrastructure::io_priority::set_thread_priority(priority);

                let walk_start = std::time::Instant::now();
                // The parallel scanner may call back from several threads.
                // Limit UI traffic while still publishing the first partial total.
                let last_progress = std::sync::Mutex::new(None::<Instant>);
                let result =
                    crate::infrastructure::windows::folder_size::calculate_folder_size_parallel(
                        &path,
                        &cancel_worker,
                        |partial| {
                            if cancel_worker.load(Ordering::Acquire)
                                || req_gen != generation_worker.load(Ordering::Acquire)
                            {
                                return;
                            }
                            let mut last = last_progress.lock().unwrap();
                            let now = Instant::now();
                            if last.is_some_and(|sent| now.duration_since(sent) < Duration::from_millis(100)) {
                                return;
                            }
                            *last = Some(now);
                            let _ = res_tx.send(BatchSizeResult {
                                folder_path: path.clone(),
                                summary: Some(FolderContentSummary::size_only(partial)),
                                complete: false,
                                cancelled: false,
                                service_failure: false,
                                request_epoch: req_epoch,
                                request_generation: req_gen,
                            });
                            ctx.request_repaint();
                        },
                    );
                let walk_ms = walk_start.elapsed().as_millis() as u64;
                crate::infrastructure::io_trace::record_folder_size_walk(walk_ms);
                if walk_ms >= 500 {
                    log::info!(
                        "[FOLDER-SIZE] Batch fallback path={} took_ms={}",
                        path.display(),
                        walk_ms
                    );
                }

                // Only send if scan completed (not cancelled).
                if !cancel_worker.load(Ordering::Acquire)
                    && req_gen == generation_worker.load(Ordering::Acquire)
                {
                    acknowledge_cancel.acknowledged = true;
                    let _ = res_tx.send(BatchSizeResult {
                        folder_path: path,
                        summary: result.map(|result| FolderContentSummary::complete(
                            result.total_size,
                            result.file_count,
                            result.folder_count,
                        )),
                        complete: true,
                        cancelled: false,
                        service_failure: false,
                        request_epoch: req_epoch,
                        request_generation: req_gen,
                    });
                    ctx.request_repaint();
                }

                crate::infrastructure::io_priority::reset_thread_priority();
            }
        })
    {
        log::error!("[FOLDER-SIZE] Failed to spawn batch worker thread: {e}. Folder size calculation disabled.");
    }

    (batch_tx, res_rx, generation)
}

/// NTFS volumes whose indexing is on get folder sizes from the service; the
/// others use the local recursive scan.
pub(super) fn is_indexed_ntfs_volume(path: &std::path::Path) -> bool {
    !crate::infrastructure::indexing_drives::is_disabled_for_path(path) && is_ntfs_volume(path)
}

/// Check if a path resides on an NTFS filesystem.
/// Uses `GetVolumeInformationW` with the drive root.
fn is_ntfs_volume(path: &std::path::Path) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetVolumeInformationW;

    let root = match path.components().next() {
        Some(std::path::Component::Prefix(prefix)) => {
            let s = prefix.as_os_str().to_string_lossy();
            if s.len() >= 2 && s.as_bytes()[1] == b':' {
                format!("{}\\", &s[..2])
            } else {
                return false;
            }
        }
        _ => return false,
    };

    let root_wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    let mut fs_name = [0u16; 16];

    let ok = unsafe {
        GetVolumeInformationW(
            PCWSTR(root_wide.as_ptr()),
            None,
            None,
            None,
            None,
            Some(&mut fs_name),
        )
    };

    if ok.is_err() {
        return false;
    }

    String::from_utf16_lossy(&fs_name)
        .trim_end_matches('\0')
        .eq_ignore_ascii_case("NTFS")
}

#[cfg(test)]
mod tests {
    use super::{
        merge_cache_invalidation_entries, prepare_folder_size_request, CacheInvalidationEntry,
    };
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    fn invalidation(
        path: &str,
        force: bool,
        preserve_folder_cover_metadata: bool,
        rename_to: Option<&str>,
    ) -> CacheInvalidationEntry {
        CacheInvalidationEntry {
            path: PathBuf::from(path),
            force,
            preserve_folder_cover_metadata,
            rename_to: rename_to.map(PathBuf::from),
        }
    }

    #[test]
    fn cache_invalidation_merge_keeps_strongest_flags() {
        let entries = vec![
            invalidation("a.png", false, true, None),
            invalidation("a.png", true, false, None),
        ];

        let merged = merge_cache_invalidation_entries(entries);

        assert_eq!(merged.len(), 1);
        assert!(merged[0].force);
        assert!(!merged[0].preserve_folder_cover_metadata);
    }

    #[test]
    fn folder_preview_cache_invalidation_keeps_renames_ordered_when_names_are_reused() {
        let entries = vec![
            invalidation("a.png", false, true, Some("b.png")),
            invalidation("replacement.png", false, true, Some("a.png")),
            invalidation("a.png", false, true, Some("cover.png")),
        ];
        let merged = merge_cache_invalidation_entries(entries);
        let moves: Vec<_> = merged
            .iter()
            .map(|entry| (entry.path.as_path(), entry.rename_to.as_deref()))
            .collect();
        use std::path::Path;
        assert_eq!(
            moves,
            [
                (Path::new("a.png"), Some(Path::new("b.png"))),
                (Path::new("replacement.png"), Some(Path::new("a.png"))),
                (Path::new("a.png"), Some(Path::new("cover.png"))),
            ]
        );
    }

    #[test]
    fn folder_preview_watcher_invalidation_cannot_reorder_replacements_of_one_cover() {
        let merged = merge_cache_invalidation_entries(vec![
            invalidation("last.png", false, true, None),
            invalidation("first.png", false, true, Some("cover.png")),
            invalidation("last.png", false, true, Some("cover.png")),
            invalidation("first.png", false, true, None),
        ]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].path, PathBuf::from("first.png"));
        assert_eq!(merged[1].path, PathBuf::from("last.png"));
        assert!(merged
            .iter()
            .all(|entry| entry.rename_to.as_deref() == Some(std::path::Path::new("cover.png"))));
    }

    #[test]
    fn cache_invalidation_merge_uses_latest_rename_destination() {
        let entries = vec![
            invalidation("a.png", false, true, Some("b.png")),
            invalidation("a.png", false, true, Some("c.png")),
        ];

        let merged = merge_cache_invalidation_entries(entries);

        assert_eq!(merged[0].rename_to, Some(PathBuf::from("c.png")));
    }

    #[test]
    fn cache_invalidation_merge_uses_latest_rename_or_delete_intent() {
        let rename_then_delete = merge_cache_invalidation_entries(vec![
            invalidation("a.png", false, true, Some("b.png")),
            invalidation("a.png", true, false, None),
        ]);
        let delete_then_rename = merge_cache_invalidation_entries(vec![
            invalidation("a.png", true, false, None),
            invalidation("a.png", false, true, Some("b.png")),
        ]);

        assert_eq!(rename_then_delete[0].rename_to, None);
        assert_eq!(
            delete_then_rename[0].rename_to,
            Some(PathBuf::from("b.png"))
        );
        assert!(delete_then_rename[0].force);
        assert!(!delete_then_rename[0].preserve_folder_cover_metadata);
    }

    #[test]
    fn generic_invalidation_does_not_cancel_queued_rename() {
        let merged = merge_cache_invalidation_entries(vec![
            invalidation("a.png", false, true, Some("b.png")),
            invalidation("a.png", false, true, None),
        ]);

        assert_eq!(merged[0].rename_to, Some(PathBuf::from("b.png")));
    }

    #[test]
    fn cancelled_queued_folder_size_request_is_not_prepared_for_execution() {
        let cancel = AtomicBool::new(true);
        let latest_request_id = AtomicU64::new(0);

        assert!(!prepare_folder_size_request(&cancel, &latest_request_id, 7));
        assert!(!cancel.load(Ordering::Acquire));

        latest_request_id.store(8, Ordering::Release);
        assert!(prepare_folder_size_request(&cancel, &latest_request_id, 8));
    }
}
