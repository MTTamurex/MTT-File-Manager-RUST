mod changed_covers;
mod folder_budget;
mod folder_cover_drain;
#[cfg(test)]
mod preview_tests;
mod upload_order;

use super::inactive_paths::InactivePaths;
use crate::app::operations::thumbnails::pending;
use crate::app::state::{visible_items_for_snapshot, ImageViewerApp};
use crate::infrastructure::diagnostic_logger::{
    diag_info, field_bool, field_duration_ms, field_label, field_u64,
};
use crate::ui::cache::{
    prepare_texture_slot, LOW_RAM_GPU_MAX_DYNAMIC_TEXTURE_CACHE_ITEMS,
    MAX_DYNAMIC_FOLDER_PREVIEW_ITEMS, MAX_DYNAMIC_TEXTURE_CACHE_ITEMS,
    MIN_DYNAMIC_TEXTURE_CACHE_ITEMS,
};
use eframe::egui;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use folder_cover_drain::{folder_cover_followups, FolderCoverThumbnailUploadIndex};
use upload_order::UploadOrder;

const MAX_INCOMING_THUMBNAIL_MSGS_PER_FRAME: usize = 96;
const CRITICAL_FRAME_TIME_MS: f32 = 33.33;
const SEVERE_FRAME_TIME_MS: f32 = 25.0;
const MAX_INCOMING_THUMBNAIL_BUDGET_MS: u64 = 4;
const MIN_INCOMING_THUMBNAIL_BUDGET_MS: u64 = 2;
const TEXTURE_CACHE_RETUNE_INTERVAL_MS: u64 = 900;
const TEXTURE_CACHE_RETUNE_MIN_DELTA_ITEMS: usize = 16;
const DIAG_SLOW_TEXTURE_UPLOAD_THRESHOLD: Duration = Duration::from_millis(8);
const CONSERVATIVE_WGPU_MAX_INCOMING_THUMBNAIL_MSGS_PER_FRAME: usize = 48;

fn live_frame_pressure_ms(app: &ImageViewerApp) -> f32 {
    app.last_actual_frame_ms.max(app.frame_time_avg_ms)
}

fn compute_texture_cache_target_items(
    app: &ImageViewerApp,
    frame_pressure_ms: f32,
    open_tabs: usize,
    is_scrolling: bool,
    is_video_playing: bool,
) -> usize {
    let visible_base = app.current_dynamic_texture_keep_count() as f32;
    let tab_factor: f32 = if open_tabs <= 5 { 1.0 } else { 0.90 };

    let queue_pending = app.thumbnail_queue.pending_count();
    let upload_pending = app.pending_thumbnails.len();
    let pipeline_backlog = queue_pending.saturating_add(upload_pending);

    let backlog_boost = if pipeline_backlog >= 900 {
        96
    } else if pipeline_backlog >= 600 {
        72
    } else if pipeline_backlog >= 320 {
        48
    } else if pipeline_backlog >= 140 {
        24
    } else {
        0
    };

    let frame_headroom_boost = 0;

    let frame_penalty = if frame_pressure_ms > CRITICAL_FRAME_TIME_MS {
        80
    } else if frame_pressure_ms > SEVERE_FRAME_TIME_MS {
        52
    } else if frame_pressure_ms > 20.0 {
        24
    } else {
        0
    };

    let activity_penalty = if is_video_playing && is_scrolling {
        48
    } else if is_video_playing {
        30
    } else if is_scrolling {
        12
    } else {
        0
    };

    let raw_target =
        ((visible_base * tab_factor).round() as i32) + backlog_boost + frame_headroom_boost
            - frame_penalty
            - activity_penalty;

    let max_texture_items = if app.uses_aggressive_gpu_memory_policy() {
        LOW_RAM_GPU_MAX_DYNAMIC_TEXTURE_CACHE_ITEMS
            .max(visible_base as usize)
            .min(MAX_DYNAMIC_TEXTURE_CACHE_ITEMS)
    } else {
        MAX_DYNAMIC_TEXTURE_CACHE_ITEMS
    };

    raw_target.clamp(
        MIN_DYNAMIC_TEXTURE_CACHE_ITEMS as i32,
        max_texture_items as i32,
    ) as usize
}

fn log_slow_texture_upload(
    kind: &'static str,
    elapsed: Duration,
    width: u32,
    height: u32,
    is_opengl: bool,
    is_vulkan: bool,
) {
    if elapsed < DIAG_SLOW_TEXTURE_UPLOAD_THRESHOLD {
        return;
    }

    diag_info(
        "thumbnail_upload",
        "slow_load_texture",
        &[
            field_label("kind", kind),
            field_duration_ms("elapsed", elapsed),
            field_u64("width", width as u64),
            field_u64("height", height as u64),
            field_bool("opengl", is_opengl),
            field_bool("vulkan", is_vulkan),
        ],
    );
}

impl ImageViewerApp {
    pub(super) fn process_thumbnail_upload_pipeline(&mut self, ctx: &egui::Context) -> bool {
        self.process_changed_cover_thumbnails();
        let mut received_any = false;
        let mut incoming_count = 0usize;
        let is_burst = self.is_in_restore_burst();
        let is_opengl = self.is_opengl_backend();
        let use_opengl_performance_policy = self.uses_opengl_specific_performance_policy();
        let is_vulkan = self.is_vulkan_backend();
        let use_conservative_upload_policy = self.uses_conservative_thumbnail_upload_policy();
        let frame_pressure_ms = live_frame_pressure_ms(self);
        // Both file views refresh their timestamps during visual interpolation.
        // Use the same settling window as the renderer so texture work cannot
        // return to idle throughput midway through the visible motion tail.
        let is_scrolling = self.thumbnail_scroll_is_settling();
        let is_performance_critical = !is_burst && frame_pressure_ms > CRITICAL_FRAME_TIME_MS;
        let is_performance_severe = !is_burst && frame_pressure_ms > SEVERE_FRAME_TIME_MS;
        // During burst, ignore frame pressure for intake — the slow frames are caused
        // by OS paging, not by actual rendering load.  A generous budget lets us
        // drain the worker channel and queue items for upload faster.
        let incoming_budget = if is_burst {
            if use_opengl_performance_policy {
                Duration::from_millis(4)
            } else {
                Duration::from_millis(8)
            }
        } else if frame_pressure_ms > CRITICAL_FRAME_TIME_MS {
            Duration::from_millis(MIN_INCOMING_THUMBNAIL_BUDGET_MS)
        } else {
            Duration::from_millis(MAX_INCOMING_THUMBNAIL_BUDGET_MS)
        };
        let incoming_start = Instant::now();
        let mut not_found_failures: Vec<PathBuf> = Vec::new();
        let mut successful_thumb_paths: Vec<PathBuf> = Vec::new();
        let mut folder_cover_upload_index = None;

        let eviction_visible = self.visible_grid_paths_snapshot();
        let visible_paths = eviction_visible.as_ref().filter(|_| is_scrolling);
        // The detail panel can be showing a selection outside both grids.
        let protected_count = eviction_visible.as_ref().map_or(0, |paths| paths.len());
        let visible_texture_keep = self
            .current_dynamic_texture_keep_count()
            .max(protected_count.min(MAX_DYNAMIC_TEXTURE_CACHE_ITEMS));
        if let Some(visible_paths) = eviction_visible.as_ref() {
            self.cache_manager.promote_visible(visible_paths);
        }
        if self.cache_manager.texture_cache.cap().get() < visible_texture_keep {
            self.cache_manager
                .retune_texture_cache_capacity(visible_texture_keep);
        }

        let visible_folder_preview_keep = self
            .current_dynamic_folder_preview_keep_count()
            .max(protected_count.min(MAX_DYNAMIC_FOLDER_PREVIEW_ITEMS));
        if self.cache_manager.folder_preview_cache.cap().get() < visible_folder_preview_keep {
            self.cache_manager
                .retune_folder_preview_cache_capacity(visible_folder_preview_keep);
        }

        let visible_rgba_budget = self.current_thumbnail_rgba_budget_bytes();
        self.cache_manager.retune_rgba_budget(visible_rgba_budget);
        // Keep the decoded-RGBA cache deeper than the texture cache. With both
        // caches at the same depth their entries were evicted in lockstep, so an
        // item coming back into view always missed the RAM cache and paid a
        // worker round trip (measured: `th_ram=0` through entire scroll
        // sessions). The byte budget above still bounds total memory.
        self.cache_manager.retune_rgba_cache_capacity(
            visible_texture_keep
                .saturating_mul(3)
                .min(MAX_DYNAMIC_TEXTURE_CACHE_ITEMS),
        );

        let dynamic_pending_limit = self.current_pending_thumbnail_upload_limit();
        let dynamic_pending_byte_limit = self.current_pending_thumbnail_upload_byte_limit();
        let mut pending_thumbnail_bytes = self.pending_thumbnail_rgba_bytes();

        // Reduce intake when pending queue is already backlogged to spread
        // GPU upload work across more frames and prevent frame-time spikes.
        // During burst mode, skip the throttle — we want to fill the queue fast.
        let effective_incoming_cap = if use_opengl_performance_policy && is_scrolling {
            24
        } else if use_conservative_upload_policy && is_scrolling {
            32
        } else if is_burst {
            if use_opengl_performance_policy {
                24
            } else if use_conservative_upload_policy {
                CONSERVATIVE_WGPU_MAX_INCOMING_THUMBNAIL_MSGS_PER_FRAME
            } else {
                MAX_INCOMING_THUMBNAIL_MSGS_PER_FRAME
            }
        } else if self.pending_thumbnails.len() > dynamic_pending_limit / 2 {
            if use_conservative_upload_policy {
                24
            } else {
                48
            }
        } else if use_opengl_performance_policy {
            48
        } else if use_conservative_upload_policy {
            CONSERVATIVE_WGPU_MAX_INCOMING_THUMBNAIL_MSGS_PER_FRAME
        } else {
            MAX_INCOMING_THUMBNAIL_MSGS_PER_FRAME
        };

        let mut inactive_panel_paths = InactivePaths::new(
            self.dual_panel_enabled,
            self.dual_panel_inactive_state.as_ref(),
        );
        while incoming_count < effective_incoming_cap {
            if self.pending_thumbnails.len() >= dynamic_pending_limit
                || pending_thumbnail_bytes >= dynamic_pending_byte_limit
                || incoming_start.elapsed() >= incoming_budget
            {
                break;
            }
            let result = match self.image_receiver.try_recv() {
                Ok(data) => data,
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => break,
            };

            incoming_count += 1;
            if !self
                .cache_manager
                .loading_set
                .accepts_result(&result, &self.thumbnail_request_epochs)
            {
                continue;
            }
            let thumbnail_data = result.data;

            // A worker can have claimed a shared request before one panel
            // navigated. Its empty cancellation is not a completed upgrade.
            let generation = thumbnail_data.generation;
            if generation != self.generation
                && ((thumbnail_data.image_data.is_empty()
                    && !self.thumbnail_generation_gate.accepts(generation))
                    || !inactive_panel_paths.contains(&thumbnail_data.path))
            {
                self.cache_manager
                    .cancel_thumbnail_load(&thumbnail_data.path);
                continue;
            }

            if thumbnail_data.image_data.is_empty() {
                if thumbnail_data.not_found
                    || crate::workers::thumbnail::is_permanent_failure(&thumbnail_data.path)
                {
                    self.cache_manager.finish_loading(&thumbnail_data.path);
                    self.cache_manager
                        .mark_as_failed(thumbnail_data.path.clone());
                    if thumbnail_data.not_found {
                        not_found_failures.push(thumbnail_data.path);
                    }
                } else {
                    self.cache_manager
                        .cancel_thumbnail_load(&thumbnail_data.path);
                    log::debug!(
                        "[THUMB-UPLOAD] transient thumbnail miss for {:?}; allowing automatic retry",
                        thumbnail_data.path
                    );
                }

                continue;
            }

            self.cache_manager.finish_loading(&thumbnail_data.path);
            self.cache_manager
                .failed_thumbnails
                .pop(&thumbnail_data.path);
            crate::workers::thumbnail::clear_failure_cache(&thumbnail_data.path);

            let index = folder_cover_upload_index.get_or_insert_with(|| {
                let other = self.dual_panel_inactive_state.as_ref();
                FolderCoverThumbnailUploadIndex::new(
                    [
                        &self.items,
                        &self.all_items,
                        other.map_or(&[], visible_items_for_snapshot),
                    ],
                    self.folder_cover_rows.for_panels(&self.all_items, other),
                )
            });
            let follow_cover = self.show_folder_previews && index.has_folders();
            if index.should_skip(
                &thumbnail_data.path,
                self.selected_file
                    .as_ref()
                    .map(|selected| selected.path.as_path()),
                eviction_visible.as_ref(),
            ) {
                if follow_cover {
                    successful_thumb_paths.push(thumbnail_data.path);
                }
                received_any = true;
                continue;
            }

            if let Some(existing) = pending::find(
                &self.cache_manager,
                &mut self.pending_thumbnails,
                &thumbnail_data.path,
            ) {
                pending_thumbnail_bytes = pending::merge(
                    existing,
                    thumbnail_data,
                    pending_thumbnail_bytes,
                    self.thumbnail_generation_gate.visible_generations(),
                );
                continue;
            }

            if self.cache_manager.thumbnail_already_cached(&thumbnail_data) {
                continue;
            }

            self.cache_manager
                .start_pending_upload(thumbnail_data.path.clone());
            if follow_cover {
                successful_thumb_paths.push(thumbnail_data.path.clone());
            }
            pending_thumbnail_bytes =
                pending_thumbnail_bytes.saturating_add(thumbnail_data.image_data.len());
            // Queue admission alone must not trigger the caller's repaint for
            // a visual change. Schedule the next drain after checking eligibility.
            self.pending_thumbnails.push_back(thumbnail_data);
        }

        // With no offscreen uploads allowed, a full queue of deferred items
        // would block both RAM hits during paint and the next worker drain.
        let (max_items, max_bytes) = upload_order::pending_limits(
            self.pending_thumbnails.iter().map(|t| t.path.as_path()),
            pending_thumbnail_bytes,
            dynamic_pending_limit,
            dynamic_pending_byte_limit,
            visible_paths.filter(|_| is_performance_critical),
        );
        pending_thumbnail_bytes = self.trim_pending_thumbnail_uploads(
            pending_thumbnail_bytes,
            eviction_visible.as_ref(),
            max_items,
            max_bytes,
        );

        if self.handle_missing_cover_sources(not_found_failures) {
            received_any = true;
        }

        // File results include ordinary cache hits and can arrive before the
        // writer commits. Discover missing covers here; refresh existing
        // textures only on a confirmed change from process_changed_cover_thumbnails.
        if self.show_folder_previews && !successful_thumb_paths.is_empty() {
            let followups = folder_cover_followups(
                &successful_thumb_paths,
                self.folder_cover_rows
                    .for_panels(&self.all_items, self.dual_panel_inactive_state.as_ref()),
            );

            if !followups.folders_to_scan.is_empty() {
                self.request_folder_scans_batch(followups.folders_to_scan);
            }

            for folder_path in followups.previews_to_load {
                if !self.cache_manager.has_folder_preview(&folder_path) {
                    // An existing disk or RAM hit can go straight to the grid.
                    self.request_folder_preview_load(folder_path);
                }
            }
        }

        let is_video_playing = self.is_video_playing_docked();

        let open_tabs = self.tab_manager.count().max(1);

        // Resizing an LRU may free many texture handles. Defer only this optional
        // foreground maintenance while Glow is visually scrolling; pressure and
        // background/minimized trimming remain independent paths.
        let freeze_cache_retune = use_opengl_performance_policy && (is_burst || is_scrolling);
        if !freeze_cache_retune
            && self.last_texture_cache_retune.elapsed()
                >= Duration::from_millis(TEXTURE_CACHE_RETUNE_INTERVAL_MS)
        {
            let queue_pending = self.thumbnail_queue.pending_count();
            let upload_pending = self.pending_thumbnails.len();
            // During burst, report low pressure so the cache size stays at its
            // maximum — shrinking the LRU now would evict textures we just uploaded.
            let retune_pressure = if is_burst { 10.0 } else { frame_pressure_ms };
            let target_texture_items = compute_texture_cache_target_items(
                self,
                retune_pressure,
                open_tabs,
                is_scrolling,
                is_video_playing,
            )
            .max(visible_texture_keep);

            let current_texture_items = self.cache_manager.texture_cache.cap().get();
            if current_texture_items.abs_diff(target_texture_items)
                >= TEXTURE_CACHE_RETUNE_MIN_DELTA_ITEMS
            {
                let retune_texture_items = if target_texture_items < current_texture_items {
                    let delta = current_texture_items - target_texture_items;
                    let shrink = if delta > 200 {
                        (delta / 3).max(64)
                    } else if delta > 64 {
                        (delta / 4).max(32)
                    } else {
                        16
                    };
                    current_texture_items
                        .saturating_sub(shrink)
                        .max(target_texture_items)
                } else {
                    target_texture_items
                };

                let applied_texture_items = self
                    .cache_manager
                    .retune_texture_cache_capacity(retune_texture_items);

                if applied_texture_items != current_texture_items {
                    log::debug!(
                        "[PERF-TEXTURE-CACHE] old={} new={} target={} frame_pressure_ms={:.1} tabs={} queue_pending={} upload_pending={} scrolling={} video={}",
                        current_texture_items,
                        applied_texture_items,
                        target_texture_items,
                        frame_pressure_ms,
                        open_tabs,
                        queue_pending,
                        upload_pending,
                        is_scrolling,
                        is_video_playing,
                    );
                }
            }

            let current_folder_preview_items = self.cache_manager.folder_preview_cache.cap().get();
            if current_folder_preview_items.abs_diff(visible_folder_preview_keep)
                >= TEXTURE_CACHE_RETUNE_MIN_DELTA_ITEMS
            {
                self.cache_manager
                    .retune_folder_preview_cache_capacity(visible_folder_preview_keep);
            }

            // The decoded cache already has its own depth and byte budget above.
            self.last_texture_cache_retune = Instant::now();
        }

        let tab_upload_boost = if open_tabs <= 1 {
            1.25
        } else if open_tabs <= 3 {
            1.10
        } else if open_tabs >= 6 {
            0.90
        } else {
            1.0
        };

        // During restore burst, bypass the adaptive throttle entirely. The
        // conservative wgpu profile still uses a lower fixed cap to avoid a
        // large wave of queued staging allocations after restore.
        //
        // `ctx.load_texture` records an egui texture update; Glow applies the
        // underlying OpenGL transfer later in the renderer. The OpenGL-specific
        // admission caps remain available behind the temporary policy switch.
        let base_max_uploads = if is_burst {
            if use_opengl_performance_policy {
                2
            } else if use_conservative_upload_policy {
                if is_scrolling {
                    6
                } else {
                    16
                }
            } else {
                48
            }
        } else if is_performance_critical {
            1
        } else if is_performance_severe {
            if use_opengl_performance_policy {
                1
            } else {
                2
            }
        } else if is_video_playing && is_scrolling {
            if use_opengl_performance_policy {
                2
            } else if use_conservative_upload_policy {
                3
            } else {
                4
            }
        } else if is_scrolling {
            if use_opengl_performance_policy {
                2
            } else if use_conservative_upload_policy {
                3
            } else {
                6
            }
        } else if is_video_playing {
            if use_opengl_performance_policy {
                3
            } else if use_conservative_upload_policy {
                4
            } else {
                5
            }
        } else if use_opengl_performance_policy {
            8
        } else {
            12
        };

        let base_max_uploads = ((base_max_uploads as f32) * tab_upload_boost)
            .round()
            .clamp(
                1.0,
                if is_burst {
                    if use_opengl_performance_policy {
                        4.0
                    } else if use_conservative_upload_policy {
                        16.0
                    } else {
                        64.0
                    }
                } else if use_conservative_upload_policy {
                    12.0
                } else {
                    16.0
                },
            ) as usize;

        let perf_scale = if is_burst {
            // During burst the frame_time_avg is inflated by OS paging; don't penalise.
            1.0
        } else if self.frame_time_avg_ms <= 0.0 {
            1.0
        } else if self.frame_time_avg_ms < 12.0 {
            1.25
        } else if self.frame_time_avg_ms < 18.0 {
            1.0
        } else if self.frame_time_avg_ms < 24.0 {
            0.85
        } else {
            0.7
        };
        let max_uploads_per_frame = if is_burst {
            // Burst: don't reduce through perf_scale; use the burst cap directly.
            base_max_uploads
        } else {
            let max_uploads = if use_conservative_upload_policy {
                16.0
            } else {
                20.0
            };
            ((base_max_uploads as f32) * perf_scale)
                .round()
                .clamp(1.0, max_uploads) as usize
        };

        let mut uploads_this_frame = 0;
        let upload_start = Instant::now();
        let now = Instant::now();
        if now.duration_since(self.last_upload_budget_update) > Duration::from_millis(750) {
            let target_budget_ms = if self.frame_time_avg_ms <= 0.0 {
                self.upload_budget_ms
            } else if self.frame_time_avg_ms < 12.0 {
                8.0
            } else if self.frame_time_avg_ms < 18.0 {
                6.0
            } else if self.frame_time_avg_ms < 24.0 {
                4.0
            } else {
                3.0
            };
            if (self.upload_budget_ms - target_budget_ms).abs() >= 0.5 {
                self.upload_budget_ms = target_budget_ms.clamp(2.0, 10.0);
                self.upload_budget_persist_pending = true;
            }
            if self.upload_budget_persist_pending {
                self.enqueue_upload_budget();
            }
            self.last_upload_budget_update = now;
        }

        let base_budget_ms = if is_burst {
            if use_opengl_performance_policy {
                2.0
            } else if use_conservative_upload_policy {
                if is_scrolling {
                    4.0
                } else {
                    6.0
                }
            } else {
                16.0
            }
        } else if is_video_playing && is_scrolling {
            self.upload_budget_ms * 0.6
        } else if is_video_playing {
            self.upload_budget_ms * 0.75
        } else if is_scrolling {
            if use_opengl_performance_policy {
                2.0
            } else if use_conservative_upload_policy {
                4.0
            } else {
                self.upload_budget_ms * 0.85
            }
        } else if use_conservative_upload_policy {
            self.upload_budget_ms.min(8.0)
        } else {
            self.upload_budget_ms
        };
        let upload_budget_ms = if is_burst {
            base_budget_ms
        } else {
            let max_budget_ms = if use_conservative_upload_policy {
                8.0
            } else {
                10.0
            };
            (base_budget_ms * perf_scale).clamp(2.0, max_budget_ms)
        };
        let upload_budget = Duration::from_millis(upload_budget_ms.round() as u64);

        // Borrow the visible paths just for this drain. A lone upload needs no ranking.
        let mut order = UploadOrder::default();
        if self.pending_thumbnails.len() > 1 {
            order.add_panel(
                self.view_mode,
                &self.group_projection,
                &self.visible_group_paths,
                &self.items,
                self.visible_index_range,
            );
            if let Some(panel) = self
                .dual_panel_inactive_state
                .as_ref()
                .filter(|_| self.dual_panel_enabled)
            {
                order.add_panel(
                    panel.view_mode,
                    &panel.group_projection,
                    &panel.visible_group_paths,
                    visible_items_for_snapshot(panel),
                    panel.visible_index_range,
                );
            }
        }
        let selected_upload_path = self.selected_file.as_ref().map(|file| file.path.as_path());

        let offscreen_upload_budget = if is_scrolling {
            if is_performance_critical {
                0
            } else if is_performance_severe || use_opengl_performance_policy {
                1
            } else {
                2
            }
        } else {
            usize::MAX
        };
        let mut offscreen_uploads = 0usize;
        let discard_offscreen_pending =
            (use_opengl_performance_policy || use_conservative_upload_policy) && is_scrolling;
        let max_offscreen_discards = max_uploads_per_frame.saturating_mul(8).max(8);
        let mut offscreen_discards = 0usize;
        let mut waiting_for_scroll = false;

        // Cover changes between intake and upload can change the referenced paths.
        let mut inactive_panel_paths = InactivePaths::new(
            self.dual_panel_enabled,
            self.dual_panel_inactive_state.as_ref(),
        );
        while uploads_this_frame < max_uploads_per_frame {
            if upload_start.elapsed() >= upload_budget {
                break;
            }

            // A deferred selection must not keep winning over visible work.
            // Leave ineligible items in place until the budget allows them.
            let visible_only = visible_paths.filter(|_| {
                is_performance_critical
                    || (!discard_offscreen_pending && offscreen_uploads >= offscreen_upload_budget)
            });
            if let Some(next_upload_idx) = order.next_index(
                self.pending_thumbnails
                    .iter()
                    .map(|thumb| thumb.path.as_path()),
                selected_upload_path,
                visible_only,
            ) {
                let thumbnail_data = if next_upload_idx == 0 {
                    self.pending_thumbnails.pop_front()
                } else {
                    self.pending_thumbnails.remove(next_upload_idx)
                };
                let Some(thumbnail_data) = thumbnail_data else {
                    break;
                };
                pending_thumbnail_bytes =
                    pending_thumbnail_bytes.saturating_sub(thumbnail_data.image_data.len());

                if thumbnail_data.generation != self.generation
                    && !inactive_panel_paths.contains(&thumbnail_data.path)
                {
                    self.cache_manager.discard_pending_upload(
                        &thumbnail_data.path,
                        thumbnail_data.width.max(thumbnail_data.height),
                    );
                    continue;
                }

                if let Some(vis) = visible_paths {
                    if !vis.contains(&thumbnail_data.path) {
                        if discard_offscreen_pending {
                            self.cache_manager.discard_pending_upload(
                                &thumbnail_data.path,
                                thumbnail_data.width.max(thumbnail_data.height),
                            );
                            offscreen_discards += 1;
                            if offscreen_discards >= max_offscreen_discards {
                                break;
                            }
                            continue;
                        }

                        offscreen_uploads += 1;
                    }
                }

                if self.cache_manager.thumbnail_already_cached(&thumbnail_data) {
                    self.cache_manager
                        .finish_pending_upload(&thumbnail_data.path);
                    continue;
                }

                let path = thumbnail_data.path;
                let width = thumbnail_data.width;
                let height = thumbnail_data.height;
                let rgba_data = thumbnail_data.image_data;
                let premultiplied = thumbnail_data.premultiplied;
                let is_interactive = matches!(
                    thumbnail_data.priority,
                    crate::infrastructure::io_priority::IOPriority::Interactive
                );

                // Skip upload for paths pending deletion — the item was removed
                // externally and the texture would be immediately stale.
                if self
                    .file_operation_state
                    .pending_deletions
                    .contains_key(&path)
                {
                    self.cache_manager
                        .discard_pending_upload(&path, width.max(height));
                    continue;
                }

                let is_selected = self
                    .selected_file
                    .as_ref()
                    .is_some_and(|selected_file| selected_file.path == path);

                // Compute preview minimum size before `path` is moved into cache operations.
                let preview_min_size_for_selected: u32 = if is_selected {
                    crate::domain::thumbnail::detail_preview_size(&path)
                } else {
                    0
                };

                let is_visible = eviction_visible
                    .as_ref()
                    .is_some_and(|paths| paths.contains(&path));
                if !(is_interactive || is_selected || is_visible)
                    && self.cache_manager.texture_cache.len()
                        >= self.cache_manager.texture_cache.cap().get()
                {
                    self.cache_manager
                        .discard_pending_upload(&path, width.max(height));
                    continue;
                }

                // Validate the worker-produced RGBA buffer before it reaches
                // egui::ColorImage::from_rgba_*. A crafted or corrupt buffer with
                // inconsistent dimensions would otherwise panic or over-allocate.
                if !crate::domain::thumbnail::is_valid_rgba_buffer(
                    width,
                    height,
                    crate::domain::thumbnail::MAX_THUMBNAIL_SIDE,
                    rgba_data.len(),
                ) {
                    log::warn!(
                        "[THUMB-UPLOAD] Rejected invalid RGBA buffer for {:?} (w={} h={} len={})",
                        path.file_name().unwrap_or_default(),
                        width,
                        height,
                        rgba_data.len()
                    );
                    self.cache_manager
                        .discard_pending_upload(&path, width.max(height));
                    continue;
                }
                if !prepare_texture_slot(
                    &mut self.cache_manager.texture_cache,
                    &path,
                    eviction_visible.as_ref(),
                ) {
                    self.cache_manager
                        .discard_pending_upload(&path, width.max(height));
                    continue;
                }

                let texture_name = path.to_string_lossy().into_owned();

                let color_image = if premultiplied {
                    egui::ColorImage::from_rgba_premultiplied(
                        [width as usize, height as usize],
                        &rgba_data,
                    )
                } else {
                    egui::ColorImage::from_rgba_unmultiplied(
                        [width as usize, height as usize],
                        &rgba_data,
                    )
                };

                let texture_upload_start = Instant::now();
                let texture =
                    ctx.load_texture(texture_name, color_image, egui::TextureOptions::LINEAR);
                log_slow_texture_upload(
                    "thumbnail",
                    texture_upload_start.elapsed(),
                    width,
                    height,
                    is_opengl,
                    is_vulkan,
                );

                self.cache_manager.thumbnail_trace.record_upload(&path);
                self.cache_manager
                    .finish_thumbnail_upload(&path, thumbnail_data.requested_bucket);
                let should_cache_rgba = !use_conservative_upload_policy
                    || is_selected
                    || is_visible
                    || eviction_visible.is_none();
                if should_cache_rgba {
                    self.cache_manager.put_rgba_for_bucket(
                        path.clone(),
                        rgba_data,
                        width,
                        height,
                        thumbnail_data.requested_bucket,
                    );
                    // Visible entries were promoted once before the drain. Only
                    // an offscreen insertion can move ahead of that whole set.
                    if let Some(visible_paths) = eviction_visible.as_ref().filter(|_| !is_visible) {
                        self.cache_manager.promote_visible_rgba(visible_paths);
                    }
                }
                self.cache_manager
                    .put_thumbnail(path.clone(), texture.clone());

                if is_selected {
                    let tex_dim = width.max(height);
                    // Only promote to selected_thumbnail when the uploaded texture
                    // meets the resolution the detail panel requires; otherwise a
                    // low-res upload from a smaller request can replace a pending
                    // high-res placeholder with a blurry thumbnail.
                    if tex_dim >= preview_min_size_for_selected {
                        self.selected_thumbnail = Some(texture);
                    } else if preview_min_size_for_selected > 0 {
                        // Best-effort: if we've already attempted the required quality
                        // bucket and the result is still smaller than ideal, accept it
                        // as the best available.  This happens with video files whose
                        // thumbnails cannot be extracted at higher resolutions.
                        let effective_req_size =
                            self.effective_thumbnail_request_size_px(preview_min_size_for_selected);
                        let required_bucket =
                            crate::workers::thumbnail::processing::get_bucket_size(
                                effective_req_size,
                            );
                        // A newer request can already be in flight. Only the
                        // completed request describes the pixels being displayed.
                        if thumbnail_data.requested_bucket >= required_bucket {
                            if !self.cache_manager.best_effort_notified.contains(&path) {
                                self.cache_manager.best_effort_notified.insert(path.clone());
                                diag_info(
                                    "thumbnail_upload",
                                    "selected_best_effort",
                                    &[
                                        field_u64("tex_dim", tex_dim as u64),
                                        field_u64(
                                            "logical_req_size",
                                            preview_min_size_for_selected as u64,
                                        ),
                                        field_u64("effective_req_size", effective_req_size as u64),
                                        field_u64("required_bucket", required_bucket as u64),
                                    ],
                                );
                            }
                            self.selected_thumbnail = Some(texture);
                        }
                    }
                }

                uploads_this_frame += 1;
                received_any = true;
            } else {
                // A spent per-frame allowance renews next frame. Only a zero
                // allowance keeps all remaining offscreen work blocked.
                waiting_for_scroll =
                    offscreen_upload_budget == 0 && !self.pending_thumbnails.is_empty();
                break;
            }
        }

        // A time or message limit can coincide with the last worker reply.
        // Check the channel after the drain, using the space actually freed.
        let has_more_incoming = !self.image_receiver.is_empty();
        self.thumbnail_uploads_waiting_for_scroll = waiting_for_scroll;
        if upload_order::needs_repaint(
            waiting_for_scroll,
            has_more_incoming,
            self.pending_thumbnails.len(),
            pending_thumbnail_bytes,
            dynamic_pending_limit,
            dynamic_pending_byte_limit,
        ) {
            ctx.request_repaint();
        }

        if received_any && (is_burst || incoming_count >= 32 || uploads_this_frame >= 8) {
            log::debug!(
                "[PERF-THUMB-UPLOAD] incoming={} uploads={} pending={} max_uploads={} upload_budget_ms={:.1} frame_pressure_ms={:.1} tabs={} burst={} critical={} severe={} scrolling={} video={}",
                incoming_count,
                uploads_this_frame,
                self.pending_thumbnails.len(),
                max_uploads_per_frame,
                upload_budget_ms,
                frame_pressure_ms,
                open_tabs,
                is_burst,
                is_performance_critical,
                is_performance_severe,
                is_scrolling,
                is_video_playing,
            );
        }

        let conservative = self.uses_conservative_folder_preview_policy();
        let folder_budget = folder_budget::Frame {
            conservative,
            critical: is_performance_critical,
            scrolling: is_scrolling,
            playing: is_video_playing,
            burst: is_burst,
            file_backlog: !self.pending_thumbnails.is_empty() || has_more_incoming,
            spare_uploads: max_uploads_per_frame.saturating_sub(uploads_this_frame),
            spare_time: upload_budget.saturating_sub(upload_start.elapsed()),
        };
        let (folder_previews_uploaded, more) = folder_budget.drain(|| {
            let data = self.folder_preview_receiver.try_recv().ok()?;
            Some(self.upload_folder_preview_data(
                ctx,
                data,
                conservative,
                is_scrolling,
                eviction_visible.as_ref(),
            ))
        });
        if more {
            ctx.request_repaint();
        }
        if received_any || folder_previews_uploaded {
            self.cache_manager
                .enforce_texture_byte_budgets(eviction_visible.as_ref());
        }
        if let Some(mut paths) = eviction_visible {
            paths.clear();
            self.visible_paths_cache = paths;
        }
        received_any || folder_previews_uploaded
    }

    /// Uploads cached artwork immediately; revalidated corrections replace it
    /// later. Known invalidations and appearance changes still cancel old jobs.
    fn upload_folder_preview_data(
        &mut self,
        ctx: &egui::Context,
        data: crate::workers::folder_preview_worker::FolderPreviewData,
        use_conservative_policy: bool,
        is_scrolling: bool,
        visible_paths: Option<&crate::ui::cache::FxHashSet<PathBuf>>,
    ) -> bool {
        if data.appearance != self.folder_preview_variant() || !data.validity.is_current() {
            return false;
        }
        // Background validation must not finish a newer foreground load (e.g.
        // a larger bucket requested after the cached image was displayed).
        if !data.is_background_validation() {
            self.cache_manager.finish_folder_preview_loading(&data.path);
        }

        let listing = self.folder_preview_listing(&data.path);
        if !listing.relevant {
            if data.replaces_texture() && (data.retry_after_source_change || data.image.is_some()) {
                // In dual-panel mode this folder can leave the visible listing
                // without the remaining panel's texture cache being released.
                self.cache_manager.invalidate_folder_preview(&data.path);
            }
            return false;
        }
        let hint_changed = listing
            .cover
            .is_some_and(|cover| cover != data.cover_path.as_deref());
        if !hint_changed && data.placeholder && data.image.is_none() {
            if self
                .cache_manager
                .retry_missing_folder_preview_source(&data.path)
            {
                self.retry_folder_cover_refresh(&data.path);
            }
            return false;
        }
        if data.retry_after_source_change || hint_changed {
            // Reuse the existing debounced refresh path; a changing media
            // file must not cause either a stale texture or a busy retry loop.
            self.retry_folder_cover_refresh(&data.path);
            // A transient read failure can still display an empty folder until
            // the retry. Never display pixels from a different cover.
            if hint_changed || data.image.is_none() || !data.validity.is_current() {
                return false;
            }
        }
        let offscreen_during_scroll_lod = use_conservative_policy
            && is_scrolling
            && !data.replaces_texture()
            && visible_paths.is_some_and(|visible| !visible.contains(&data.path));
        if offscreen_during_scroll_lod {
            return false;
        }

        let Some(image) = &data.image else {
            if data.replaces_texture() && data.cache_source.is_some() {
                self.cache_manager.mark_folder_preview_validated(&data.path);
            }
            return false;
        };

        let cached_size = self
            .cache_manager
            .folder_preview_cache
            .peek(&data.path)
            .map(|existing| existing.size());
        if data.placeholder {
            // A smaller retained texture would otherwise request an upgrade
            // every cooldown, bypassing the worker's bounded retries.
            self.cache_manager
                .mark_folder_preview_unavailable(&data.path);
        } else if data.replaces_texture()
            && cached_size.is_some_and(|size| size[0] > image.width() || size[1] > image.height())
        {
            // A low-resolution validation must not downgrade a newer LOD load.
            // Refresh at the current display size instead.
            self.retry_folder_cover_refresh(&data.path);
            return false;
        }
        if cached_size.is_some_and(|size| data.should_keep_texture(size)) {
            return false;
        }

        if data.validation_pending {
            self.cache_manager.mark_folder_preview_pending(&data.path);
        } else if !data.placeholder {
            self.cache_manager.mark_folder_preview_validated(&data.path);
        }
        // Refresh the RAM copy even when all GPU slots are visible. This can
        // be a correction to a previously cached cover.
        if let Some(preview) = data.cached_preview() {
            self.cache_manager
                .put_folder_preview_rgba(data.path.clone(), preview);
        } else {
            self.cache_manager.remove_folder_preview_rgba(&data.path);
        }
        if !prepare_texture_slot(
            &mut self.cache_manager.folder_preview_cache,
            &data.path,
            visible_paths,
        ) {
            return false;
        }
        if cached_size.is_some() {
            self.cache_manager
                .folder_preview_trace
                .record_upload_size_diff();
        } else {
            self.cache_manager
                .folder_preview_trace
                .record_upload_no_cache();
        }
        let mut texture_name = String::from("folder_preview_");
        texture_name.push_str(data.path.to_string_lossy().as_ref());
        self.cache_manager.folder_preview_trace.record_upload();
        let texture_upload_start = Instant::now();
        let texture = ctx.load_texture(texture_name, image.clone(), egui::TextureOptions::LINEAR);
        log_slow_texture_upload(
            "folder_preview",
            texture_upload_start.elapsed(),
            image.width() as u32,
            image.height() as u32,
            self.is_opengl_backend(),
            self.is_vulkan_backend(),
        );

        self.cache_manager.put_folder_preview_for_cover(
            data.path,
            texture,
            data.cover_path,
            data.cache_source,
            data.placeholder,
        );
        true
    }
}
