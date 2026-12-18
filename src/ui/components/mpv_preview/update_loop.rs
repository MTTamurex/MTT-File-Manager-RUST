use super::*;

impl MpvPreview {
    pub fn update(&mut self, _ui: &mut egui::Ui, _frame: Option<&eframe::Frame>) {
        if !self.show_player {
            self.osc_active = false;
            self.set_visibility(false);
            return;
        }

        let ui = _ui;

        // Reserve space for the video. If forced_size is set (detached mode with control bar), use it.
        let size = if let Some(forced) = self.forced_size {
            forced
        } else if self.is_detached() {
            ui.available_size()
        } else {
            let available = ui.available_size();
            // The details panel keeps its preview to part of its height.
            let preview_height = (available.x * 0.6)
                .min(300.0)
                .min(crate::ui::preview_panel::preview_height_limit(ui.ctx()));
            egui::vec2(available.x, preview_height)
        };
        let (rect, _response) = ui.allocate_exact_size(size, egui::Sense::hover());
        // Also cover initialization failures and time before the native surface appears.
        ui.painter().rect_filled(rect, 0.0, egui::Color32::BLACK);
        if self.is_docked() {
            crate::ui::video_overlay::set_video_rect(ui.ctx(), rect);
        }

        // Track mouse activity for autohide controls (movement-based)
        if let Some(pos) = ui.input(|i| i.pointer.hover_pos()) {
            if rect.contains(pos) {
                let moved = self
                    .last_mouse_pos
                    .map(|prev| prev.distance(pos) > 2.0)
                    .unwrap_or(true);
                if moved {
                    self.last_mouse_activity = Some(Instant::now());
                    self.last_mouse_pos = Some(pos);
                }
            }
        }

        // Init MPV and child window
        if self.mpv.is_none() {
            let video_gpu = crate::ui::components::mpv::video_gpu::VideoGpu::from_settings();
            match Self::create_mpv_instance() {
                Ok(m) => {
                    let m = Arc::new(m);
                    let _ = m.set_property("keep-open", "always");

                    // Mandatory configuration for NVIDIA RTX VSR
                    // We must use D3D11 backend and D3D11 VA hardware decoding
                    if let Err(e) = m.set_property("vo", "gpu") {
                        log::warn!("[MpvPreview] Failed to set vo=gpu: {:?}", e);
                    }
                    if let Err(e) = m.set_property("gpu-api", "d3d11") {
                        log::warn!("[MpvPreview] Failed to set gpu-api=d3d11: {:?}", e);
                    }
                    if let Err(e) = m.set_property("gpu-context", "d3d11") {
                        log::warn!("[MpvPreview] Failed to set gpu-context=d3d11: {:?}", e);
                    }
                    if let Err(e) = m.set_property("hwdec", "d3d11va") {
                        log::warn!("[MpvPreview] Failed to set hwdec=d3d11va: {:?}", e);
                    }
                    let host_tuning = super::host_tuning::PreviewHostTuning::from_env();
                    log::info!("[MpvPreview] host tuning: {}", host_tuning.summary());
                    if let Some(flip) = host_tuning.flip {
                        let _ = m.set_property("d3d11-flip", flip);
                    }
                    video_gpu.apply(&m);

                    // Use a balanced baseline profile for 4K stability.
                    // display-resample + interpolation can overload some GPUs in fullscreen.
                    let _ = m.set_property("video-sync", "audio");
                    let _ = m.set_property("interpolation", false);
                    let _ = m.set_property("tscale", "linear");
                    let _ = m.set_property("framedrop", "vo");

                    // Detail-panel playback only reads local files. Avoid retaining a
                    // growing read-ahead cache and keep defensive demuxer limits small.
                    let _ = m.set_property("cache", "no");
                    let _ = m.set_property("demuxer-max-bytes", MPV_DOCKED_DEMUXER_MAX_BYTES);
                    let _ =
                        m.set_property("demuxer-max-back-bytes", MPV_DOCKED_DEMUXER_MAX_BACK_BYTES);

                    let _ = m.set_property("pause", true);

                    // PERF FASE 2: Start async event loop for push-based state updates
                    self.start_event_loop_internal(m.clone(), ui.ctx().clone());

                    self.mpv = Some(m);
                    self.set_audio_normalizer(self.audio_normalizer_enabled);

                    // Apply initial volume
                    self.set_volume(self.initial_volume);

                    if MPV_OSC_POC_ENABLED {
                        if let Some(mpv_ref) = &self.mpv {
                            let input_cursor = mpv_ref.get_property::<bool>("input-cursor").ok();
                            let script_count =
                                mpv_ref.get_property::<i64>("script-list/count").ok();
                            log::debug!(
                                "[MpvPreview][OSC-POC] input-cursor={:?}, script-list/count={:?}",
                                input_cursor,
                                script_count
                            );
                        }
                    }
                }
                Err(e) => {
                    log::error!("[MpvPreview] Failed to create MPV: {:?}", e);
                    return;
                }
            }
        }

        self.surface.ensure_main_hwnd(_frame);
        if let Some(m) = &self.mpv {
            self.surface.ensure_child_window(m);
        }
        // Never start loading into an unpositioned, default-sized native window.
        self.surface.sync_rect(ui, rect, self.surface_anchor());

        if let Some(m) = self.mpv.clone() {
            self.sync_fullscreen_from_mpv(ui, &m);
            self.sync_osc_runtime_state(&m);
            self.sync_vsr_flags_from_mpv(&m);
        }

        self.update_docked_profile();

        // Load file once
        if self.loaded_path.as_ref() != Some(&self.path) {
            // SAFETY: Don't open files that are actively being downloaded/written.
            // mpv/libmpv opens files with potentially restrictive sharing flags,
            // which can cause sharing violations that cancel active downloads.
            if crate::infrastructure::windows::file_flags::is_file_unsafe_to_read_fast(&self.path) {
                log::debug!(
                    "[MpvPreview] Skipping file unsafe to read (download in progress): {:?}",
                    self.path.file_name()
                );
                // Mark as loaded to avoid re-checking every frame while download continues.
                // The file watcher will trigger a refresh when the download completes.
                self.loaded_path = Some(self.path.clone());
                self.cancel_waiting_file_load();
            } else if let Some(m) = self.mpv.clone() {
                // Close the publication gate before any graph/load command can expose B.
                let generation = self.begin_file_load();
                self.configure_media_graph();

                let path_str = self.path.to_string_lossy().to_string();
                let load_succeeded = match m.command("loadfile", &[&path_str]) {
                    Ok(()) => true,
                    Err(error) => {
                        log::warn!(
                            "[MpvPreview] Failed to load {}: {:?}",
                            self.path.display(),
                            error
                        );
                        false
                    }
                };

                // PERF: Async sidecar subtitle search (moved off render thread)
                let video_path = self.path.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let result = mpv_playback::find_sidecar_subtitle(&video_path);
                    let _ = tx.send(result);
                });
                self.sidecar_rx = Some(rx);
                self.pending_external_subtitle = None;

                if self.play_on_init {
                    let _ = m.set_property("pause", false);
                    self.play_on_init = false;
                }
                if load_succeeded {
                    self.tracks_need_query.store(generation, Ordering::Release);
                }
                self.finish_file_load(generation, load_succeeded);
            }
            self.loaded_path = Some(self.path.clone());
        }

        // PERF: Check async sidecar subtitle result (non-blocking)
        if let Some(rx) = &self.sidecar_rx {
            if let Ok(result) = rx.try_recv() {
                self.pending_external_subtitle = result;
                self.sidecar_rx = None;
            }
        }

        // PERF: Use cached duration from event loop instead of synchronous FFI
        let file_ready = self
            .state
            .try_read()
            .map(|s| s.duration > 0.0)
            .unwrap_or(false);

        // Load pending sidecar subtitle when file is ready
        if file_ready {
            if let Some(sidecar) = self.pending_external_subtitle.take() {
                if let Err(e) = self.load_external_subtitle(&sidecar) {
                    log::error!("[MPV] Failed to auto-load sidecar subtitle: {}", e);
                }
                // Re-query tracks after subtitle add
                self.tracks_need_query
                    .store(self.file_load_gate.generation(), Ordering::Release);
            }
        }

        // PERF: Tracks are now queried by the background event loop
        if self.cached_tracks.is_none() {
            if let Ok(state) = self.state.try_read() {
                if state.tracks_ready {
                    self.cached_tracks =
                        Some((state.audio_tracks.clone(), state.subtitle_tracks.clone()));
                }
            }
        }

        // PERF: Deinterlace detection moved to event loop; apply filter only on state change
        {
            let interlaced = match self.state.try_read() {
                Ok(s) => Some(s.interlaced),
                Err(_) => None,
            };
            if let Some(interlaced) = interlaced {
                if interlaced != self.last_interlaced {
                    self.last_interlaced = interlaced;
                    self.apply_deinterlace_state(interlaced);
                }
            }
        }

        if self.osc_active {
            if let Some(m) = self.mpv.clone() {
                self.forward_osc_input(ui, rect, &m);
            }
        }

        // Keep MPV focus while native OSC is active so it can handle input events.
        let should_force_main_focus = !self.osc_active;
        if should_force_main_focus {
            self.surface.ensure_focus_on_main();
        }

        // Context menu removed - controls now in control bar.
        self.set_visibility(self.is_visible);
    }

    /// How the native surface follows a main-window resize until the next
    /// layout: the preview panel is docked to the right edge, a detached
    /// window keeps its position and fullscreen fills the viewport.
    fn surface_anchor(&self) -> crate::infrastructure::windows::owned_surface::Anchor {
        use crate::infrastructure::windows::owned_surface::Anchor;
        match self.mode {
            VideoMode::Docked => Anchor::TopRight,
            VideoMode::Detached => Anchor::TopLeft,
            VideoMode::Fullscreen => Anchor::Fill,
        }
    }
}
