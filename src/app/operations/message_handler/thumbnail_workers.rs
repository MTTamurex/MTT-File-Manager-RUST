mod icons;

use super::cover_updates::{self, CoverUpdate};
use crate::app::folder_size_state::FolderContentSummary;
use crate::app::operations::thumbnails::icons::{remove_loading_extension, shared_extension_key};
use crate::app::state::ImageViewerApp;
use eframe::egui;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn upsert_folder_content_summary(
    cache: &mut lru::LruCache<PathBuf, FolderContentSummary>,
    folder_path: PathBuf,
    summary: FolderContentSummary,
) {
    if let Some(existing) = cache.get_mut(&folder_path) {
        *existing = if summary.has_counts() {
            summary
        } else {
            existing.with_total_size(summary.total_size)
        };
    } else {
        cache.put(folder_path, summary);
    }
}

impl ImageViewerApp {
    pub(crate) fn discard_icon_worker_results_for_background(&mut self) {
        while let Ok((path, _, icon_size, request_id, _, _, _)) = self.icon_res_receiver.try_recv()
        {
            self.loading_icons.remove(&path, icon_size, request_id);
            if let Some(key) = shared_extension_key(&path, icon_size) {
                remove_loading_extension(&mut self.loading_extensions, &key, request_id);
            }
        }
    }

    pub(super) fn process_cover_worker_results(&mut self, ctx: &egui::Context) {
        let t0 = Instant::now();

        // Cap per-frame processing to keep message handling responsive under heavy cover streams.
        // Cover events are in-memory item updates (no I/O), so the non-conservative
        // path can drain a cold grid's discovery results in fewer frames — each
        // frame that waits here also delays the preview requests they enqueue.
        const MAX_COVER_EVENTS_PER_FRAME: usize = 128;
        const COVER_EVENT_BUDGET: Duration = Duration::from_millis(6);
        const CONSERVATIVE_MAX_COVER_EVENTS_PER_FRAME: usize = 12;
        const CONSERVATIVE_COVER_EVENT_BUDGET: Duration = Duration::from_millis(3);
        let (max_cover_events_per_frame, cover_event_budget) =
            if self.uses_conservative_folder_preview_policy() {
                (
                    CONSERVATIVE_MAX_COVER_EVENTS_PER_FRAME,
                    CONSERVATIVE_COVER_EVENT_BUDGET,
                )
            } else {
                (MAX_COVER_EVENTS_PER_FRAME, COVER_EVENT_BUDGET)
            };
        let mut cover_updates: std::collections::HashMap<
            std::path::PathBuf,
            Option<std::path::PathBuf>,
        > = std::collections::HashMap::with_capacity(max_cover_events_per_frame);
        let mut processed = 0usize;
        let mut has_more = false;

        while processed < max_cover_events_per_frame {
            if processed > 0 && t0.elapsed() >= cover_event_budget {
                has_more = true;
                break;
            }
            match self.cover_worker_receiver.try_recv() {
                Ok((folder_path, cover_opt)) => {
                    cover_updates.insert(folder_path, cover_opt);
                    processed += 1;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
            }
        }

        let t_recv = Instant::now();

        if processed >= max_cover_events_per_frame {
            has_more = true;
        }

        if cover_updates.is_empty() {
            if has_more {
                ctx.request_repaint();
            }
            return;
        }

        let mut covers_changed = crate::ui::cache::FxHashSet::default();
        let folder_updates = CoverUpdate::Resolved(&cover_updates).apply(self, |item| {
            covers_changed.insert(item.path.clone());
        });

        let t_all_items = Instant::now();

        for (folder_path, cover) in &cover_updates {
            // A successful hint lives in the row. A later batch without it
            // must be allowed to ask again, even if the texture was evicted.
            if cover.is_some() {
                self.scanned_folders.pop(folder_path);
                self.cache_manager.resume_folder_preview_source(folder_path);
            }
            if !cover_updates::needs_invalidation(
                &self.cache_manager,
                folder_path,
                cover.as_deref(),
                covers_changed.contains(folder_path),
            ) {
                continue;
            }
            let preserve_texture = self
                .suppress_next_folder_preview_invalidation
                .remove(folder_path)
                && cover.is_some();
            // The preview worker validates cover identity and exact source
            // metadata before cache reuse. Keep disk I/O off the UI thread;
            // a changed source will miss and replace its cached preview there.
            if preserve_texture {
                self.request_folder_preview_refresh_preserving_current(folder_path.clone());
            } else {
                self.cache_manager.invalidate_folder_preview(folder_path);
            }
        }

        for folder_path in cover_updates.keys() {
            self.suppress_next_folder_preview_invalidation
                .remove(folder_path);
        }

        let preview_requests: Vec<_> =
            if !self.show_folder_previews || self.uses_conservative_folder_preview_policy() {
                // Avoid a background composition burst. Visible slots request previews
                // on demand so work remains bounded as large folder/tag views load.
                Vec::new()
            } else {
                cover_updates
                    .iter()
                    .filter_map(|(folder_path, cover_opt)| {
                        let cover_path = cover_opt.as_ref()?;
                        if self.cache_manager.has_folder_preview(folder_path)
                            || self.cache_manager.is_folder_preview_loading(folder_path)
                            || !self.folder_preview_listing(folder_path).relevant
                        {
                            return None;
                        }
                        Some((folder_path.clone(), cover_path.clone()))
                    })
                    .collect()
            };

        let bucket = self.current_folder_preview_bucket_size();
        for (folder_path, cover_path) in preview_requests {
            let _ = self.queue_folder_preview(&folder_path, bucket, Some(cover_path));
        }

        let t_items = Instant::now();

        // Trigger cleanup once per updated folder. Folder previews compose from
        // the thumbnail disk cache directly, so loading raw cover textures here
        // only creates a redundant post-preview upload wave.
        let mut none_count = 0usize;
        let mut folders_to_remove: Vec<std::path::PathBuf> = Vec::new();
        for (folder_path, cover_opt) in &cover_updates {
            match cover_opt {
                Some(_) => {}
                None => {
                    folders_to_remove.push(folder_path.clone());
                    none_count += 1;
                }
            }
        }
        self.enqueue_disk_cache_invalidations(folders_to_remove);
        // The cover worker has already removed stale cover metadata before
        // publishing None. Repeating that SQLite write here could stall input.

        let t_trigger = Instant::now();
        let total_ms = t0.elapsed().as_millis();
        if total_ms > 20 {
            log::warn!(
                "[PERF-COVERS] recv={}ms all_items={}ms arc_items={}ms trigger={}ms (updates={} removes={} all_items_len={} items_len={})",
                t_recv.duration_since(t0).as_millis(),
                t_all_items.duration_since(t_recv).as_millis(),
                t_items.duration_since(t_all_items).as_millis(),
                t_trigger.duration_since(t_items).as_millis(),
                cover_updates.len(),
                none_count,
                self.all_items.len(),
                self.items.len(),
            );
        }

        if folder_updates || has_more {
            ctx.request_repaint();
        }
    }

    pub(super) fn process_metadata_worker_results(&mut self, ctx: &egui::Context) {
        // PERF FIX (A-1): Cap + time budget to prevent stutter when many metadata
        // results arrive at once (e.g. after navigating to a large media folder).
        const MAX_METADATA_MSGS_PER_FRAME: usize = 32;
        let metadata_budget = if self.frame_time_peak_ms > 33.33 {
            Duration::from_millis(2)
        } else if self.frame_time_peak_ms > 25.0 {
            Duration::from_millis(3)
        } else {
            Duration::from_millis(4)
        };
        let start = Instant::now();
        let mut metadata_updated = false;
        let mut processed = 0usize;
        let mut has_more = false;

        while processed < MAX_METADATA_MSGS_PER_FRAME {
            if start.elapsed() >= metadata_budget {
                has_more = true;
                break;
            }
            let Ok(response) = self.metadata_res_receiver.try_recv() else {
                break;
            };
            processed += 1;
            metadata_updated |= self.apply_metadata_response(response);
        }

        if processed >= MAX_METADATA_MSGS_PER_FRAME {
            has_more = true;
        }

        if metadata_updated || has_more {
            ctx.request_repaint();
        }
    }

    pub(super) fn process_live_file_size_worker_results(&mut self, ctx: &egui::Context) {
        const MAX_LIVE_SIZE_MSGS_PER_FRAME: usize = 64;
        let live_size_budget = if self.frame_time_peak_ms > 33.33 {
            Duration::from_millis(2)
        } else if self.frame_time_peak_ms > 25.0 {
            Duration::from_millis(3)
        } else {
            Duration::from_millis(4)
        };

        let start = Instant::now();
        let mut processed = 0usize;
        let mut updated = false;
        let mut has_more = false;

        while processed < MAX_LIVE_SIZE_MSGS_PER_FRAME {
            if start.elapsed() >= live_size_budget {
                has_more = true;
                break;
            }

            let Ok(response) = self.live_file_size_res_receiver.try_recv() else {
                break;
            };

            processed += 1;
            if let Some(next_revalidation) =
                crate::app::live_file_size::accept_live_file_size_response(
                    response,
                    &mut self.live_file_size_cache,
                    &mut self.live_file_size_loading,
                    Instant::now(),
                )
            {
                updated = true;
                ctx.request_repaint_after(next_revalidation);
            }
        }

        if processed >= MAX_LIVE_SIZE_MSGS_PER_FRAME {
            has_more = true;
        }

        if updated || has_more {
            ctx.request_repaint();
        }
    }

    pub(super) fn process_file_hash_worker_results(&mut self, ctx: &egui::Context) {
        const MAX_HASH_MSGS_PER_FRAME: usize = 4;
        let hash_budget = if self.frame_time_peak_ms > 33.33 {
            Duration::from_millis(1)
        } else if self.frame_time_peak_ms > 25.0 {
            Duration::from_millis(2)
        } else {
            Duration::from_millis(3)
        };
        let start = Instant::now();
        let mut processed = 0usize;
        let mut updated = false;
        let mut has_more = false;

        while processed < MAX_HASH_MSGS_PER_FRAME {
            if start.elapsed() >= hash_budget {
                has_more = true;
                break;
            }
            let Ok((path, modified, size, result)) = self.file_hash_res_receiver.try_recv() else {
                break;
            };
            processed += 1;
            self.file_hash_loading.remove(&path);
            if let Err(msg) = &result {
                log::debug!("[FileHash] failed for {:?}: {}", path, msg);
            }

            let is_current_selection = self.selected_file.as_ref().is_some_and(|file| {
                let status = crate::app::file_hash::file_hash_status(file);
                file.path == path && status.modified == modified && status.size == size
            });

            if is_current_selection {
                self.selected_file_hash = Some((path, modified, size, result));
                updated = true;
            }
        }

        if processed >= MAX_HASH_MSGS_PER_FRAME {
            has_more = true;
        }

        if updated || has_more {
            ctx.request_repaint();
        }
    }

    pub(super) fn process_folder_size_results(&mut self) -> bool {
        const MAX_FOLDER_SIZE_MSGS_PER_FRAME: usize = 96;

        let folder_size_budget = if self.frame_time_peak_ms > 33.33 {
            Duration::from_millis(2)
        } else if self.frame_time_peak_ms > 25.0 {
            Duration::from_millis(3)
        } else {
            Duration::from_millis(4)
        };

        let start = Instant::now();
        let mut received_any = false;
        let mut processed_messages = 0usize;
        let mut has_more = false;
        let mut progress_updates: std::collections::HashMap<
            std::path::PathBuf,
            FolderContentSummary,
        > = std::collections::HashMap::new();

        while processed_messages < MAX_FOLDER_SIZE_MSGS_PER_FRAME {
            if start.elapsed() >= folder_size_budget {
                has_more = true;
                break;
            }

            let msg = match self.folder_size_state.res_receiver.try_recv() {
                Ok(msg) => msg,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    for path in self.folder_size_state.fail_all_requests(Instant::now()) {
                        progress_updates.remove(&path);
                        self.folder_size_state
                            .invalidate_calculated_folder_size(&path);
                        received_any = true;
                    }
                    break;
                }
            };
            processed_messages += 1;

            let (message_path, request_epoch, request_id, terminal) = match &msg {
                crate::app::folder_size_state::FolderSizeMessage::Progress {
                    folder_path,
                    request_epoch,
                    request_id,
                    ..
                } => (folder_path, *request_epoch, *request_id, false),
                crate::app::folder_size_state::FolderSizeMessage::Complete {
                    folder_path,
                    request_epoch,
                    request_id,
                    ..
                }
                | crate::app::folder_size_state::FolderSizeMessage::Cancelled {
                    folder_path,
                    request_epoch,
                    request_id,
                }
                | crate::app::folder_size_state::FolderSizeMessage::Failed {
                    folder_path,
                    request_epoch,
                    request_id,
                    ..
                } => (folder_path, *request_epoch, *request_id, true),
            };
            if !self
                .folder_size_state
                .is_active_request(message_path, request_id)
            {
                received_any = true;
                continue;
            }
            let current_epoch = self
                .folder_size_state
                .batch_invalidation_epoch
                .get(message_path)
                .copied()
                .unwrap_or(0);
            if request_epoch < current_epoch
                || self.folder_size_state.delete_activity.affects(message_path)
            {
                if terminal {
                    if matches!(
                        msg,
                        crate::app::folder_size_state::FolderSizeMessage::Complete { .. }
                    ) {
                        self.folder_size_state
                            .panel_wait_trace
                            .note_discarded(message_path);
                    }
                    self.folder_size_state
                        .finish_request(message_path, request_id);
                    self.folder_size_state.cache.pop(message_path);
                    self.folder_size_state
                        .invalidate_calculated_folder_size(message_path);
                    self.folder_size_state
                        .reschedule_panel_revalidation_if_stale(message_path, Instant::now());
                }
                received_any = true;
                continue;
            }

            match msg {
                crate::app::folder_size_state::FolderSizeMessage::Progress {
                    folder_path,
                    summary,
                    request_epoch: _,
                    request_id: _,
                } => {
                    // Coalesce multiple progress updates for the same folder into one cache write.
                    progress_updates.insert(folder_path, summary);
                    received_any = true;
                }
                crate::app::folder_size_state::FolderSizeMessage::Complete {
                    folder_path,
                    summary,
                    request_epoch: _,
                    request_id,
                } => {
                    progress_updates.remove(&folder_path);
                    self.folder_size_state
                        .finish_request(&folder_path, request_id);
                    self.folder_size_state
                        .cache_completed_panel_summary(folder_path.clone(), summary);
                    let preview = self.folder_size_state.awaits_revalidation(&folder_path);
                    self.folder_size_state.panel_wait_trace.note_result(
                        &folder_path,
                        request_id,
                        preview,
                    );
                    if preview {
                        // Index preview: display only, never publish to sorting,
                        // exports or the list while the journal is settling.
                        received_any = true;
                        continue;
                    }
                    self.folder_size_state.clear_failure(&folder_path);
                    *self
                        .folder_size_state
                        .batch_invalidation_epoch
                        .entry(folder_path.clone())
                        .or_insert(0) += 1;
                    self.folder_size_state
                        .cache_completed_folder_size(folder_path.clone(), summary.total_size);
                    // The service answers again for this volume: folders the
                    // list parked after a service failure need not wait out
                    // their backoff.
                    if self
                        .folder_size_state
                        .retry_parked_failures_on_volume(&folder_path, Instant::now())
                    {
                        self.ui_ctx.request_repaint();
                    }
                    self.folder_size_state.cache.put(folder_path, summary);
                    received_any = true;
                }
                crate::app::folder_size_state::FolderSizeMessage::Cancelled {
                    folder_path,
                    request_epoch: _,
                    request_id,
                } => {
                    progress_updates.remove(&folder_path);
                    self.folder_size_state
                        .finish_request(&folder_path, request_id);
                    self.folder_size_state.cache.pop(&folder_path);
                    self.folder_size_state
                        .invalidate_calculated_folder_size(&folder_path);
                    self.folder_size_state
                        .reschedule_panel_revalidation_if_stale(&folder_path, Instant::now());
                    received_any = true;
                }
                crate::app::folder_size_state::FolderSizeMessage::Failed {
                    folder_path,
                    request_epoch: _,
                    request_id,
                    retry_soon,
                } => {
                    progress_updates.remove(&folder_path);
                    self.folder_size_state
                        .finish_request(&folder_path, request_id);
                    self.folder_size_state.cache.pop(&folder_path);
                    self.folder_size_state
                        .invalidate_calculated_folder_size(&folder_path);
                    if retry_soon {
                        // Still "calculating": the panel asks again soon.
                        let delay = self
                            .folder_size_state
                            .record_service_failure(folder_path, Instant::now());
                        self.ui_ctx
                            .request_repaint_after(delay + Duration::from_millis(25));
                    } else {
                        self.folder_size_state
                            .record_failure(folder_path, Instant::now());
                    }
                    received_any = true;
                }
            }
        }

        for (folder_path, summary) in progress_updates {
            self.folder_size_state
                .batch_cache
                .put(folder_path.clone(), summary.total_size);
            upsert_folder_content_summary(&mut self.folder_size_state.cache, folder_path, summary);
        }

        if processed_messages >= MAX_FOLDER_SIZE_MSGS_PER_FRAME {
            has_more = true;
        }
        if !has_more {
            for path in self.folder_size_state.expire_requests(Instant::now()) {
                self.folder_size_state
                    .invalidate_calculated_folder_size(&path);
                received_any = true;
            }
        }

        // ── Drain batch worker results (list-view folder sizes) ──
        {
            const MAX_BATCH_PER_FRAME: usize = 120;
            let batch_started = Instant::now();
            let mut batch_count = 0usize;
            while batch_count < MAX_BATCH_PER_FRAME {
                if batch_count > 0 && batch_started.elapsed() >= Duration::from_millis(3) {
                    has_more = true;
                    break;
                }
                let result = match self.folder_size_state.batch_res_receiver.try_recv() {
                    Ok(r) => r,
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        received_any |= self.folder_size_state.fail_batch_requests();
                        break;
                    }
                };
                batch_count += 1;

                if !self.folder_size_state.finish_batch_result(&result) {
                    received_any = true;
                    continue;
                }

                let crate::app::folder_size_state::BatchSizeResult {
                    folder_path,
                    summary,
                    service_failure,
                    ..
                } = result;

                let Some(_) = summary else {
                    self.folder_size_state.selection_size.failed(&folder_path);
                    // Failed: keep the placeholder in batch_loading (no
                    // per-frame re-requests) and retry with backoff; a
                    // service-state failure retries early once the volume
                    // answers again.
                    self.folder_size_state
                        .batch_loading
                        .insert(folder_path.clone());
                    let delay = self.folder_size_state.schedule_revalidation_if_absent(
                        folder_path,
                        std::time::Instant::now(),
                        service_failure,
                    );
                    self.ui_ctx
                        .request_repaint_after(delay + Duration::from_millis(25));
                    received_any = true;
                    continue;
                };

                self.folder_size_state.clear_batch_failure(&folder_path);
                if self
                    .folder_size_state
                    .retry_parked_failures_on_volume(&folder_path, std::time::Instant::now())
                {
                    self.ui_ctx.request_repaint();
                }
                received_any = true;
            }
            if batch_count >= MAX_BATCH_PER_FRAME {
                has_more = true;
            }
            if !has_more {
                received_any |= self.folder_size_state.expire_shared_scans(Instant::now());
            }
        }

        // ── Process deferred re-invalidations ──
        // Handles the timing race between client cache invalidation and
        // the search service's 2 s USN journal polling.  If a stale value
        // was re-cached before the service updated its index, this delayed
        // pass clears BOTH caches for one fresh fetch.
        //
        // Also bumps the invalidation epoch so any in-flight result that
        // was sent before the revalidation is discarded as stale.
        {
            let now = std::time::Instant::now();
            if self
                .folder_size_state
                .should_prune_pending_revalidations(now)
            {
                for (path, release_batch_loading) in
                    self.folder_size_state.take_expired_revalidations(now)
                {
                    self.folder_size_state
                        .release_panel_revalidation(&path, now);
                    self.folder_size_state
                        .invalidate_calculated_folder_size(&path);
                    if release_batch_loading {
                        self.folder_size_state.batch_loading.remove(&path);
                    }
                    self.folder_size_state.cache.pop(&path);
                    // Keep active work bounded by its existing timeout instead
                    // of repeatedly aborting/restarting it during continuous writes.
                    // The epoch below still rejects results from before this change.
                    // Bump epoch so in-flight results from before are rejected.
                    *self
                        .folder_size_state
                        .batch_invalidation_epoch
                        .entry(path)
                        .or_insert(0) += 1;
                    received_any = true;
                }
            }

            if self.folder_size_state.should_prune_invalidation_epochs(now) {
                self.folder_size_state.prune_stale_invalidation_epochs(now);
            }
        }

        received_any |= self.update_folder_size_sorting();

        received_any || has_more
    }
}
