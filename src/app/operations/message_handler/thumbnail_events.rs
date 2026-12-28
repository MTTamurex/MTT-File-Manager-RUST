use crate::app::state::ImageViewerApp;
use crate::domain::file_entry::FileEntry;
use eframe::egui;
use std::time::{Duration, Instant};

mod failure;
mod folder_selection;
#[cfg(test)]
mod tests;
mod timeout;

fn defer_inactive_items_rebuild(
    path: &str,
    item_count: usize,
    loading: bool,
    hold_visible: bool,
) -> bool {
    if !loading {
        return false;
    }

    // The receiver cancels partial folder sorts. Keep large listings pending
    // until the end marker submits the final sort.
    hold_visible
        || (!super::thumbnail_rebuild::should_inline_inactive_items_rebuild(item_count)
            && !path.is_empty()
            && !crate::domain::special_paths::is_virtual_path(path))
}

impl ImageViewerApp {
    pub(super) fn process_streaming_and_thumbnail_events(
        &mut self,
        ctx: &egui::Context,
        process_visual_results: bool,
    ) -> Instant {
        let mut diagnostic_stage =
            crate::infrastructure::diagnostic_logger::navigation_trace::Stage::new("stream_setup");
        const MAX_FILE_BATCHES_PER_FRAME: usize = 48;
        const FILE_BATCH_BUDGET_MS: u64 = 5;

        // 1. STREAMING: Receive incremental batches of FileEntry (filtered by generation)
        // BLOCKING: Process all available file entries in batch

        if self.process_folder_load_failures(ctx) {
            return Instant::now();
        }

        // Determine inactive panel generation for routing (if dual panel active)
        let inactive_gen: Option<usize> = if self.dual_panel_enabled {
            self.dual_panel_inactive_state
                .as_ref()
                .map(|s| s.generation)
        } else {
            None
        };

        let mut saw_end_of_load = false;
        let mut processed_batches = 0usize;
        let mut has_more_stream_batches = false;
        let stream_start = Instant::now();
        diagnostic_stage.lap("stream_receive");

        // Collect batches destined for the inactive panel (processed after the loop)
        let mut inactive_batches: Vec<Vec<FileEntry>> = Vec::new();
        let mut inactive_saw_end = false;

        while processed_batches < MAX_FILE_BATCHES_PER_FRAME {
            if stream_start.elapsed() >= std::time::Duration::from_millis(FILE_BATCH_BUDGET_MS) {
                has_more_stream_batches = true;
                break;
            }
            match self.file_entry_receiver.try_recv() {
                Ok((gen_id, mut new_batch)) => {
                    processed_batches += 1;

                    if gen_id == self.generation {
                        // ── Active panel batch ──
                        if !self.note_stream_progress(ctx, stream_start) {
                            continue;
                        }
                        if new_batch.is_empty() {
                            saw_end_of_load = true;
                        } else {
                            let all_items_will_be_empty =
                                self.pending_all_items_clear || self.all_items.is_empty();
                            let rebuild_first_tag_batch_now =
                                crate::domain::special_paths::is_tag_view_path(
                                    &self.navigation_state.current_path,
                                ) && self.items.is_empty()
                                    && all_items_will_be_empty;
                            if self.pending_all_items_clear {
                                self.capture_stale_items_snapshot();
                                self.all_items_mut().clear();
                                self.pending_all_items_clear = false;
                            }
                            self.pending_items_count =
                                self.pending_items_count.saturating_add(new_batch.len());
                            self.pending_items_rebuild = true;
                            self.reconcile_restored_covers(&mut new_batch);
                            self.all_items_mut().extend(new_batch);
                            if rebuild_first_tag_batch_now {
                                // Submit immediately for first paint, but keep sorting
                                // and grouping off the UI thread even for small tags.
                                self.spawn_items_rebuild_job();
                                self.clear_pending_items_rebuild_flags();
                                self.last_items_rebuild = Instant::now();
                                ctx.request_repaint();
                            }
                        }
                    } else if let Some(ig) = inactive_gen {
                        if gen_id == ig {
                            // ── Inactive panel batch ──
                            if new_batch.is_empty() {
                                inactive_saw_end = true;
                            } else {
                                inactive_batches.push(new_batch);
                            }
                        }
                        // else: stale generation, discard
                    }
                    // else: stale generation, discard
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
            }
        }

        if processed_batches >= MAX_FILE_BATCHES_PER_FRAME {
            has_more_stream_batches = true;
        }

        let t_stream_recv = Instant::now();
        diagnostic_stage.lap("stream_rebuild");

        // Process active panel end-of-load / rebuild
        if saw_end_of_load {
            self.handle_items_after_end_of_load(ctx, process_visual_results);
        } else if self.pending_items_rebuild && process_visual_results {
            self.maybe_schedule_stream_items_rebuild(ctx);
        } else if has_more_stream_batches {
            ctx.request_repaint();
        }

        // Process inactive panel batches via with_inactive_panel
        if !inactive_batches.is_empty() || inactive_saw_end {
            self.apply_inactive_panel_batches(
                inactive_batches,
                inactive_saw_end,
                ctx,
                process_visual_results,
            );
        } else if process_visual_results {
            self.maybe_rebuild_inactive_panel_items(ctx);
        }

        // The next frame may still contain either panel's final marker.
        self.check_stream_timeouts(ctx, stream_start, has_more_stream_batches);

        let t_rebuild = Instant::now();
        diagnostic_stage.lap("stream_covers");

        if process_visual_results {
            self.process_cover_worker_results(ctx);
        }
        let streaming_done = Instant::now();
        diagnostic_stage.lap("stream_icons");
        if process_visual_results {
            self.process_icon_worker_results(ctx);
        }
        let t_icons = Instant::now();
        diagnostic_stage.lap("stream_thumbnail_uploads");
        let mut received_any =
            process_visual_results && self.process_thumbnail_upload_pipeline(ctx);
        let t_thumbs = Instant::now();
        diagnostic_stage.lap("stream_metadata");

        // Under frame pressure, preserve smoothness by deferring lower-priority
        // metadata/folder-size processing to subsequent frames.
        let pressure_budget = if self.frame_time_peak_ms > 33.33 {
            Duration::from_millis(10)
        } else if self.frame_time_peak_ms > 25.0 {
            Duration::from_millis(12)
        } else {
            Duration::from_millis(16)
        };
        let should_defer_low_priority = stream_start.elapsed() >= pressure_budget;

        // 5. Metadata worker results (lower priority than visible media uploads)
        if !should_defer_low_priority {
            self.process_metadata_worker_results(ctx);
            self.process_live_file_size_worker_results(ctx);
            self.process_file_hash_worker_results(ctx);
        } else if self.metadata_loading.current().is_some() {
            // A deferred frame may consume the worker's only repaint notification.
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        let t_meta = Instant::now();
        diagnostic_stage.lap("stream_folder_sizes");

        // 6. Folder size updates (lowest priority in critical frames)
        if !should_defer_low_priority
            || self.folder_size_state.next_request_timeout(Instant::now()) == Some(Duration::ZERO)
        {
            received_any |= self.process_folder_size_results();
        } else if !self.folder_size_state.pending_revalidation.is_empty()
            || !self.folder_size_state.batch_claims.is_empty()
            || !self.folder_size_state.active_requests.is_empty()
            || self.folder_size_sorting_needs_update()
        {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        let t_sizes = Instant::now();

        let total_ms = stream_start.elapsed().as_millis();
        if total_ms > 50 {
            log::warn!(
                "[PERF-STREAM] recv={}ms rebuild={}ms covers={}ms | icons={}ms meta={}ms thumbs={}ms sizes={}ms (batches={} items={} eol={})",
                t_stream_recv.duration_since(stream_start).as_millis(),
                t_rebuild.duration_since(t_stream_recv).as_millis(),
                streaming_done.duration_since(t_rebuild).as_millis(),
                t_icons.duration_since(streaming_done).as_millis(),
                t_meta.duration_since(t_thumbs).as_millis(),
                t_thumbs.duration_since(t_icons).as_millis(),
                t_sizes.duration_since(t_thumbs).as_millis(),
                processed_batches,
                self.pending_items_count,
                saw_end_of_load,
            );
        }

        if received_any || has_more_stream_batches {
            ctx.request_repaint();
        }

        t_sizes
    }

    /// Apply collected batches to the inactive panel via state swap.
    /// Avoids calling `handle_items_after_end_of_load` directly (which has
    /// global side-effects); instead performs lightweight filter + sort.
    fn apply_inactive_panel_batches(
        &mut self,
        batches: Vec<Vec<FileEntry>>,
        saw_end: bool,
        ctx: &egui::Context,
        process_visual_results: bool,
    ) {
        let ctx2 = ctx.clone();
        let tab_id = self.tab_manager.active().id;
        let inactive_panel = self.dual_panel_active.other();
        self.with_inactive_panel(|app| {
            if !app.note_stream_progress(ctx, Instant::now()) {
                return;
            }
            for mut batch in batches {
                if app.pending_all_items_clear {
                    app.capture_stale_items_snapshot();
                    app.all_items_mut().clear();
                    app.pending_all_items_clear = false;
                }
                app.pending_items_count = app.pending_items_count.saturating_add(batch.len());
                app.pending_items_rebuild = true;
                app.reconcile_restored_covers(&mut batch);
                app.all_items_mut().extend(batch);
            }

            if saw_end {
                app.is_loading_folder = false;
                if app.pending_all_items_clear {
                    app.capture_stale_items_snapshot();
                    app.all_items_mut().clear();
                    app.pending_all_items_clear = false;
                }
                // Reconcile stale textures
                app.reconcile_stale_visual_caches();
                app.reconcile_completed_folder_selection();
                app.hold_visible_items_until_load_complete = false;
                app.loaded_path = app.navigation_state.current_path.clone();
                if super::thumbnail_rebuild::should_inline_inactive_items_rebuild(
                    app.all_items.len(),
                ) {
                    app.rebuild_inactive_items_inline();
                    app.pending_items_rebuild = false;
                    app.pending_items_count = 0;
                    app.inactive_final_items_rebuild_pending = false;
                } else {
                    app.pending_items_rebuild = true;
                    app.spawn_inactive_final_items_rebuild_job(tab_id, inactive_panel);
                }
                log::info!(
                    "[DualPanel] Inactive panel reload complete: {}",
                    app.navigation_state.current_path
                );
            }
        });
        if saw_end {
            self.maybe_clear_pending_deletions();
        }
        if process_visual_results || saw_end {
            self.maybe_rebuild_inactive_panel_items(&ctx2);
        }
        ctx2.request_repaint();
    }

    fn maybe_rebuild_inactive_panel_items(&mut self, ctx: &egui::Context) {
        if !self.dual_panel_enabled {
            return;
        }

        let ctx2 = ctx.clone();
        let mut rebuilt = false;
        self.with_inactive_panel(|app| {
            if !app.pending_items_rebuild {
                return;
            }

            if defer_inactive_items_rebuild(
                &app.navigation_state.current_path,
                app.all_items.len(),
                app.is_loading_folder,
                app.hold_visible_items_until_load_complete,
            ) {
                return;
            }

            let tab_id = app.tab_manager.active().id;
            let panel = app.dual_panel_active.other();
            let rebuild_in_flight = app.inactive_items_rebuild_registry.contains(tab_id, panel);
            if super::thumbnail_rebuild::should_spawn_inactive_items_rebuild(
                app.all_items.len(),
                rebuild_in_flight,
            ) {
                app.spawn_inactive_final_items_rebuild_job(tab_id, panel);
                return;
            }
            if !super::thumbnail_rebuild::should_inline_inactive_items_rebuild(app.all_items.len())
            {
                return;
            }

            // UX: the inactive dual-panel is still visible, so its listing must
            // reflect watcher/file-op changes as soon as the next frame arrives.
            // Keep the batch coalescing done earlier in this frame, but do not
            // throttle the visual rebuild behind the active-panel debounce.
            app.rebuild_inactive_items_inline();
            app.pending_items_rebuild = false;
            app.pending_items_count = 0;
            app.last_items_rebuild = Instant::now();
            rebuilt = true;
        });

        if rebuilt {
            ctx2.request_repaint();
        }
    }
}
