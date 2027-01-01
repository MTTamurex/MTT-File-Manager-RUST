mod system_appearance;
mod thumbnail_wakeup;
pub(crate) use thumbnail_wakeup::request_after_delay;

use crate::app::operations::preferences::PREFERENCES_FLUSH_INTERVAL;
use crate::app::ImageViewerApp;
use crate::infrastructure::windows::window_subclass::{
    is_in_size_move, layout_phase, WindowLayoutPhase,
};
use crate::ui::app;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::time::Duration;

const FILE_OP_REPAINT_INTERVAL: Duration = Duration::from_millis(100);
const CLIPBOARD_CLEANUP_RETRY_INTERVAL: Duration = Duration::from_secs(1);
// Volume arrival/removal has an immediate WM_DEVICECHANGE path. Keep polling
// only as a low-frequency fallback for missed notifications and network mounts.
const DRIVE_BITMASK_CHECK_INTERVAL: Duration = Duration::from_secs(30);
const DRIVE_INFO_REFRESH_INTERVAL: Duration = Duration::from_secs(30);
const BACKGROUND_MEMORY_MONITOR_INTERVAL: Duration = Duration::from_secs(2);

fn should_run_hidden_updates(viewport_visible: bool, minimized: bool) -> bool {
    !viewport_visible || minimized
}

fn is_minimized_for_updates(saved_minimized: bool, native_minimized: bool) -> bool {
    saved_minimized || native_minimized
}

struct RepaintDeadlineInputs {
    file_ops_in_progress: bool,
    cleanup_active: bool,
    clipboard_cleanup_pending: bool,
    preferences_save_elapsed: Option<Duration>,
    /// `None` while unfocused: drive arrival/removal still wakes the app
    /// through WM_DEVICECHANGE, and the fallback check runs on focus regain.
    drive_bitmask_check_elapsed: Option<Duration>,
    drive_info_refresh_elapsed: Option<Duration>,
    drive_health_wakeup_in: Option<Duration>,
    background_memory_monitor_active: bool,
    system_theme_poll_remaining: Option<Duration>,
    idle_trim_wakeup_in: Option<Duration>,
}

fn remaining_after_frame_check(elapsed: Duration, interval: Duration) -> Duration {
    if elapsed >= interval {
        interval
    } else {
        interval - elapsed
    }
}

/// Earliest pending background deadline, or `None` when nothing needs a
/// timed wakeup (workers and OS notifications still wake the app themselves).
fn next_background_repaint(inputs: RepaintDeadlineInputs) -> Option<Duration> {
    let mut deadline: Option<Duration> = None;
    let mut consider = |remaining: Duration| {
        deadline = Some(deadline.map_or(remaining, |current| current.min(remaining)));
    };
    if let Some(elapsed) = inputs.drive_bitmask_check_elapsed {
        consider(remaining_after_frame_check(
            elapsed,
            DRIVE_BITMASK_CHECK_INTERVAL,
        ));
    }

    if inputs.file_ops_in_progress {
        consider(FILE_OP_REPAINT_INTERVAL);
    }
    if inputs.cleanup_active {
        consider(FILE_OP_REPAINT_INTERVAL);
    }
    if inputs.clipboard_cleanup_pending {
        consider(CLIPBOARD_CLEANUP_RETRY_INTERVAL);
    }
    if let Some(elapsed) = inputs.preferences_save_elapsed {
        consider(remaining_after_frame_check(
            elapsed,
            PREFERENCES_FLUSH_INTERVAL,
        ));
    }
    if let Some(elapsed) = inputs.drive_info_refresh_elapsed {
        consider(remaining_after_frame_check(
            elapsed,
            DRIVE_INFO_REFRESH_INTERVAL,
        ));
    }
    if let Some(remaining) = inputs.drive_health_wakeup_in {
        consider(remaining);
    }
    if inputs.background_memory_monitor_active {
        consider(BACKGROUND_MEMORY_MONITOR_INTERVAL);
    }
    if let Some(remaining) = inputs.system_theme_poll_remaining {
        consider(remaining);
    }
    if let Some(remaining) = inputs.idle_trim_wakeup_in {
        consider(remaining);
    }

    deadline
}

impl ImageViewerApp {
    fn request_next_background_repaint(&self, ctx: &egui::Context) {
        let local_scope = crate::app::drive_state::DriveInfoRefreshScope::Local;
        // Periodic drive-info refreshes pause while unfocused; no wakeup for them.
        let drive_info_refresh_elapsed = (self.was_focused
            && (self.explorer_preferences.sidebar_mode.is_docked()
                || self.navigation_state.is_computer_view))
            .then(|| {
                (!self.drive_state.drive_info_refresh.is_pending(local_scope))
                    .then(|| self.drive_state.drive_info_refresh.elapsed(local_scope))
            })
            .flatten();
        let deadline = next_background_repaint(RepaintDeadlineInputs {
            file_ops_in_progress: self.file_operations_active_for_background(),
            cleanup_active: self.cleanup_state.is_working(),
            clipboard_cleanup_pending: self
                .file_operation_state
                .pending_clipboard_cleanup_sequence
                .is_some(),
            preferences_save_elapsed: self
                .preferences_pending()
                .then(|| self.preferences_last_save.elapsed()),
            drive_bitmask_check_elapsed: self
                .was_focused
                .then(|| self.drive_state.last_drive_bitmask_check.elapsed()),
            drive_info_refresh_elapsed,
            drive_health_wakeup_in: self.drive_health_next_wakeup_in(std::time::Instant::now()),
            background_memory_monitor_active: self.background_memory_trim_active,
            system_theme_poll_remaining: self.appearance_poll_remaining(),
            idle_trim_wakeup_in: self.idle_trim_wakeup_in(),
        });
        if let Some(deadline) = deadline {
            ctx.request_repaint_after(deadline);
        }
    }

    fn run_background_updates(&mut self, ctx: &egui::Context, upload_textures: bool) {
        let mut diagnostic_stage =
            crate::infrastructure::diagnostic_logger::navigation_trace::Stage::new(
                "background_setup",
            );
        if is_in_size_move() {
            self.refresh_working_set_trim_blocker(true);
            return;
        }

        self.poll_recycle_bin_notifications(ctx);
        self.poll_association_changes();

        // Cleanup scan results (worker → UI channel); runs in both branches.
        self.poll_cleanup_updates();

        let t0 = std::time::Instant::now();
        diagnostic_stage.lap("background_messages");
        if upload_textures {
            self.process_incoming_messages(ctx);
        } else {
            self.process_background_messages(ctx);
            #[cfg(feature = "online-updates")]
            self.poll_updates(ctx);
            self.retry_completed_clipboard_cleanup();
            self.flush_preferences_if_needed();
            self.run_background_memory_maintenance();
            self.reap_video_player_process();
            crate::viewer_processes::reap_exited();
            self.request_next_background_repaint(ctx);
            return;
        }
        self.retry_completed_clipboard_cleanup();
        let t1 = std::time::Instant::now();
        diagnostic_stage.lap("background_drive_requests");
        #[cfg(feature = "online-updates")]
        self.poll_updates(ctx);
        // Consume finished scans first: quiet periodic results do not wake the
        // UI, and a pending slot left unconsumed would skip the next refresh.
        self.poll_drive_scan();
        self.poll_drive_info();
        if self.file_operation_state.file_ops_in_progress == 0 {
            self.refresh_drives_if_needed();
        }
        self.request_drive_health_for_panel();

        let t2 = std::time::Instant::now();
        diagnostic_stage.lap("background_poll_results");
        self.poll_drive_health();
        self.dispatch_drive_health_requests();
        self.validate_tab_tree_reveals();
        if self.sidebar_tree.poll_loaded() {
            ctx.request_repaint();
        }
        if self.miller_columns.poll() {
            ctx.request_repaint();
        }
        if self.file_operation_state.file_ops_in_progress == 0 {
            self.sidebar_tree.refresh_expanded_if_stale();
        }

        let t3 = std::time::Instant::now();
        diagnostic_stage.lap("background_preferences");
        self.flush_preferences_if_needed();
        let t4 = std::time::Instant::now();
        diagnostic_stage.lap("background_memory_maintenance");
        self.run_memory_maintenance();
        self.maybe_log_memory_snapshot("frame");
        self.reap_video_player_process();
        crate::viewer_processes::reap_exited();
        let t5 = std::time::Instant::now();
        diagnostic_stage.lap("background_repaint");

        // The views request frames while animating. Only restore needs a burst
        // independent of visible motion and the work left in the upload queue.
        if self.is_in_restore_burst() {
            if self.uses_opengl_specific_performance_policy() {
                ctx.request_repaint_after(Duration::from_millis(16));
            } else {
                ctx.request_repaint();
            }
        } else {
            self.request_next_background_repaint(ctx);
        }

        let msg_ms = t1.duration_since(t0).as_secs_f32() * 1000.0;
        let drives_ms = t2.duration_since(t1).as_secs_f32() * 1000.0;
        let poll_ms = t3.duration_since(t2).as_secs_f32() * 1000.0;
        let prefs_ms = t4.duration_since(t3).as_secs_f32() * 1000.0;
        let memory_ms = t5.duration_since(t4).as_secs_f32() * 1000.0;
        let infra_total = msg_ms + drives_ms + poll_ms + prefs_ms + memory_ms;
        if infra_total > 50.0 {
            log::warn!(
                "[PERF] Slow infrastructure: messages={:.0}ms drives={:.0}ms poll={:.0}ms prefs={:.0}ms memory={:.0}ms",
                msg_ms, drives_ms, poll_ms, prefs_ms, memory_ms
            );
        }
    }
}

impl eframe::App for ImageViewerApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        crate::ui::wheel::cancel_pending_scroll(ctx, input);
        crate::ui::components::copy_progress_panel::filter_held_keys(ctx, input);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Floating tabs need a genuinely transparent backbuffer on both WGPU and Glow.
        // The main UI supplies its own background, including the optional effect.
        [0.0; 4]
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let _diagnostic_logic = crate::infrastructure::diagnostic_logger::SlowScope::new("logic");
        self.poll_default_file_manager_action();
        crate::gpu_backend::glow_pacing::wait_for_previous_present(frame);
        // Real inter-frame interval tracking (captures hitches that stable_dt
        // smooths away, e.g. stalls in the previous frame's paint/swap phase).
        self.track_frame_interval();
        crate::ui::frame_timing::record_frame(self, ctx, frame);
        // The startup sequence needs the HWND to cloak the window before
        // its first geometry change.
        self.ensure_window_handle(frame);
        // Startup must advance while the root viewport is still hidden.
        let startup_fonts_ready = app::apply_ready_startup_fonts(self, ctx);
        app::lifecycle::handle_startup_sequence(self, ctx, startup_fonts_ready);
        app::release_startup_cloak_when_painted(self, ctx);
        app::lifecycle::track_window_state(self, ctx);
        // Process notifications before sync_root paints this frame. Fixed
        // palettes still depend on Windows transparency and high contrast.
        if !is_in_size_move() {
            self.poll_system_appearance(ctx);
        }
        crate::ui::repaint_diagnostics::record_idle_logic(self, ctx);
        self.auto_disable_diagnostic_mode_if_needed();
        // Transfers must complete even when the source is occluded/minimized
        // and eframe only runs logic, not its tab-bar UI.
        self.poll_tab_transfer(ctx);
        self.handle_tray_and_close_events(ctx);
        // "Open in main app" requests from the disk analyzer (WM_COPYDATA
        // queue or DB fallback); no-op until startup completes.
        crate::app::operations::external_open::process_external_open_requests(self, ctx);
        let viewport_visible = ctx.input(|input| input.viewport().visible().unwrap_or(true));
        let minimized = is_minimized_for_updates(
            self.layout.saved_is_minimized,
            layout_phase() == WindowLayoutPhase::Minimized,
        );
        if should_run_hidden_updates(viewport_visible, minimized) {
            self.run_background_updates(ctx, false);
        } else {
            self.run_deferred_post_load_visual_work();
        }
        crate::app::tab_transfer::restore_ready_scroll(self);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // Vulkan and Glow explicitly opt out of DWM blending at startup.
        let alpha = frame
            .wgpu_render_state()
            .filter(|_| !self.is_vulkan_backend())
            .map(|state| &state.root_alpha);
        let active = crate::ui::theme::effects::sync_root(
            ui.ctx(),
            self.native_hwnd,
            &self.window_effects,
            alpha,
            crate::ui::theme::effects::TitleBar::Tabs,
        );
        if active || self.window_effects.image_active() {
            crate::ui::theme::effects::paint_backdrop(ui);
        } else {
            crate::ui::tab_drag_preview::paint_root_background(ui);
        }
        // Properties windows are separate viewports: keep them alive (and
        // serve their requests) even while the main window is minimized.
        self.process_properties_requests();
        crate::ui::components::properties_window::render(
            self,
            ui.ctx(),
            alpha.is_some_and(|alpha| alpha.supported()),
        );
        if is_minimized_for_updates(
            self.layout.saved_is_minimized,
            layout_phase() == WindowLayoutPhase::Minimized,
        ) {
            self.last_ui_exit = Some(std::time::Instant::now());
            return;
        }
        let ctx_owned = ui.ctx().clone();
        let ctx = &ctx_owned;
        // Real gap between painted frames (catches a window that stops painting
        // while the event loop keeps ticking).
        self.track_paint_interval();
        crate::ui::video_overlay::begin_frame(ctx);
        ui.set_style(ctx.global_style());
        let t_frame_start = std::time::Instant::now();
        let mut diagnostic_frame =
            crate::infrastructure::diagnostic_logger::navigation_trace::Frame::new(
                self.last_ui_exit,
            );

        crate::ui::interface_scale::apply(ctx, self.interface_scale);

        let primary_press_received_by_egui = ctx.input(|i| {
            i.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        ..
                    }
                )
            })
        });
        self.update_outbound_drag_input_guard(primary_press_received_by_egui);

        // True while Windows is in interactive move/resize loop (WM_ENTERSIZEMOVE..EXITSIZEMOVE).
        let is_in_size_move = is_in_size_move();

        diagnostic_frame.checkpoint("frame_input_setup");
        self.run_background_updates(ctx, true);
        diagnostic_frame.checkpoint("frame_background_updates");

        crate::ui::fonts::selection::poll(ctx, &self.app_state_db);

        // 1. Initial validation
        if self.startup_tick == 0 {

            // NOTE: Removed path.exists() check here because it can BLOCK indefinitely
            // on OneDrive cloud-only files, causing UI freeze. The file selection will
            // be cleared naturally when the user navigates away or refreshes the folder.
            // If we need this check, it should be done asynchronously in a worker thread.
        }

        let frame_ms = ctx.input(|i| i.stable_dt) * 1000.0;

        // Use the larger of egui's stable_dt and the previous frame's actual render
        // time so that throttle guards react to real rendering cost, not just the
        // inter-frame interval reported by egui (which stays ~17ms even when a frame
        // actually took 200ms+ due to OS paging / GPU wake after inactivity).
        let effective_frame_ms = frame_ms.max(self.last_actual_frame_ms);

        if frame_ms > 0.0 {
            if self.frame_time_avg_ms <= 0.0 {
                self.frame_time_avg_ms = frame_ms;
            } else {
                self.frame_time_avg_ms = self.frame_time_avg_ms * 0.9 + frame_ms * 0.1;
            }
            if self.frame_time_peak_ms <= 0.0 {
                self.frame_time_peak_ms = effective_frame_ms;
            } else {
                // During restore burst, force the peak back to the average
                // immediately.  The slow first frames are caused by OS page
                // faults, not rendering load --- keeping peak inflated starves
                // upload budgets through the adaptive throttle guards and
                // prolongs the blank-tile period.
                let decay = if self.is_in_restore_burst() {
                    0.50
                } else if self.frame_time_peak_ms > 50.0 && self.frame_time_avg_ms < 25.0 {
                    // Transient wake spike (not burst): fast recovery
                    0.70
                } else {
                    0.95
                };
                self.frame_time_peak_ms *= decay;
                if effective_frame_ms > self.frame_time_peak_ms {
                    self.frame_time_peak_ms = effective_frame_ms;
                }
            }
            self.fps_avg = if self.frame_time_avg_ms > 0.0 {
                1000.0 / self.frame_time_avg_ms
            } else {
                0.0
            };
        }

        self.ensure_computer_icon(ctx);

        // Poll background icon extractions (sidebar drive/folder icons)
        self.item_icon_loader.poll_async_icons(ctx);

        // Poll shell menu worker results (async extraction / lazy submenu loading)
        {
            use crate::infrastructure::shell_menu_worker::ShellMenuResponse;
            while let Ok(response) = self.shell_menu_res_rx.try_recv() {
                match response {
                    ShellMenuResponse::Ready { request_id, items } => {
                        let extract_all_pending = self.context_menu.selected_command_id
                            == Some(crate::application::context_menu::EXTRACT_ALL_PENDING_ID);
                        if (self.context_menu.is_open || extract_all_pending)
                            && request_id == self.shell_menu_request_id
                        {
                            let ctx_clone = ctx.clone();
                            self.apply_async_shell_items(items, &ctx_clone);
                            if extract_all_pending {
                                if let Some(command_id) =
                                    crate::app::operations::context_menu::extract_all_shell_command_id(
                                        &self.context_menu.items,
                                    )
                                {
                                    self.context_menu.selected_command_id = Some(command_id);
                                    self.context_menu.extract_all_pending_since = None;
                                } else {
                                    self.notifications.warning(
                                        rust_i18n::t!("context_menu.extract_all_unavailable")
                                            .to_string(),
                                    );
                                    self.context_menu.close();
                                    self.invalidate_context_menu_workers();
                                }
                            }
                        }
                        if request_id == self.shell_menu_request_id {
                            self.shell_menu_loading = false;
                        }
                    }
                    ShellMenuResponse::Error {
                        request_id,
                        message,
                    } => {
                        if request_id == self.shell_menu_request_id {
                            let extract_all_pending = self.context_menu.selected_command_id
                                == Some(crate::application::context_menu::EXTRACT_ALL_PENDING_ID);
                            if extract_all_pending {
                                log::debug!("[ShellMenu] Extraction error: {}", message);
                                self.notifications.warning(
                                    rust_i18n::t!("context_menu.shell_menu_error").to_string(),
                                );
                                self.context_menu.close();
                                self.invalidate_context_menu_workers();
                            } else if self.context_menu.is_open {
                                log::debug!("[ShellMenu] Extraction error: {}", message);
                                self.notifications.warning(
                                    rust_i18n::t!("context_menu.shell_menu_error").to_string(),
                                );
                                // Remove the loading placeholder on error so the menu doesn't
                                // keep showing a stale "Loading…" item.
                                self.context_menu.items.retain(|item| {
                                    item.command_string.as_deref()
                                        != Some(
                                            crate::application::context_menu::EXTRACT_ALL_PENDING_COMMAND,
                                        )
                                        && (!item.is_loading_placeholder
                                            || (self.context_menu.target_paths.len() == 1
                                                && item.command_string.as_deref()
                                                    == Some("openwith_placeholder")))
                                });
                                // Remove any trailing separator that preceded the placeholder.
                                while self
                                    .context_menu
                                    .items
                                    .last()
                                    .is_some_and(|item| item.is_separator)
                                {
                                    self.context_menu.items.pop();
                                }
                                self.context_menu.partition_items();
                            }
                            self.shell_menu_loading = false;
                        }
                    }
                    ShellMenuResponse::SubmenuLoaded {
                        request_id,
                        item_id,
                        sub_items,
                    } => {
                        if request_id == self.shell_menu_request_id {
                            let ctx_clone = ctx.clone();
                            self.apply_async_submenu_items(item_id, sub_items, &ctx_clone);
                            self.shell_menu_loading =
                                !self.context_menu.loading_submenu_ids.is_empty();
                        }
                    }
                    ShellMenuResponse::Invoked { request_id } => {
                        if request_id == self.shell_menu_request_id {
                            self.shell_menu_loading = false;
                            if self.context_menu.target_paths.iter().any(|path| {
                                self.drive_state
                                    .network_locations
                                    .iter()
                                    .any(|location| location.matches_shortcut_path(path))
                            }) {
                                self.request_network_location_refresh();
                            }
                        }
                        if self.global_search.shell_refresh_request_id == Some(request_id) {
                            self.global_search.shell_refresh_request_id = None;
                            self.request_global_search_refresh();
                        }
                    }
                }
            }
        }

        // Poll the independent Windows association worker. This path is not
        // blocked by third-party context-menu extensions.
        {
            use crate::infrastructure::open_with_worker::OpenWithResponse;
            let mut uploaded_icons = 0;
            while let Ok(response) = self.open_with_res_rx.try_recv() {
                match response {
                    OpenWithResponse::Ready { request_id, items } => {
                        if self.context_menu.is_open && request_id == self.shell_menu_request_id {
                            self.apply_open_with_items(items);
                        }
                        if request_id == self.shell_menu_request_id {
                            self.open_with_loading = false;
                        }
                    }
                    OpenWithResponse::Error {
                        request_id,
                        message,
                    } => {
                        if self.context_menu.is_open && request_id == self.shell_menu_request_id {
                            log::debug!("[OpenWith] Association enumeration failed: {}", message);
                            self.apply_open_with_fallback();
                        }
                        if request_id == self.shell_menu_request_id {
                            self.open_with_loading = false;
                        }
                    }
                    OpenWithResponse::Invoked {
                        request_id,
                        result,
                        fallback_path,
                    } => {
                        if let Err(error) = result {
                            log::warn!("[OpenWith] Handler invocation failed: {}", error);
                            if request_id == self.shell_menu_request_id {
                                if let (Some(path), Some(hwnd)) = (fallback_path, self.native_hwnd)
                                {
                                    if let Err(dialog_error) =
                                        crate::application::file_operations::open_with_dialog(
                                            &path,
                                            Some(hwnd),
                                        )
                                    {
                                        log::warn!(
                                            "[OpenWith] Fallback dialog failed for '{}': {}",
                                            path.display(),
                                            dialog_error
                                        );
                                    }
                                }
                            }
                        }
                        if request_id == self.shell_menu_request_id {
                            self.open_with_loading = false;
                        }
                    }
                    OpenWithResponse::IconReady {
                        request_id,
                        handler_id,
                        rgba,
                        width,
                        height,
                    } => {
                        if self.context_menu.is_open && request_id == self.shell_menu_request_id {
                            self.apply_open_with_icon(handler_id, rgba, width, height, ctx);
                        }
                        uploaded_icons += 1;
                        if uploaded_icons >= 8 {
                            ctx.request_repaint();
                            break;
                        }
                    }
                }
            }
        }

        // 4. External drag-and-drop: detect hover from other applications (WinRAR, Explorer)
        //    Must run BEFORE panels render so item renderers can show folder highlights.
        if !self.is_item_dragging {
            let (has_external_hover, has_external_drop) = ctx.input(|i| {
                (
                    !i.raw.hovered_files.is_empty(),
                    !i.raw.dropped_files.is_empty(),
                )
            });
            if has_external_hover || has_external_drop {
                self.external_drop_active = true;
                let native_cursor_pos = self.native_hwnd.and_then(
                    crate::infrastructure::windows::outbound_file_drag::cursor_client_position,
                );
                let egui_cursor_pos = ctx.input(|i| i.pointer.hover_pos());
                self.external_drop_pointer_pos = resolve_external_drop_pointer_position(
                    native_cursor_pos,
                    egui_cursor_pos,
                    ctx.pixels_per_point(),
                );
                self.drag_target_folder = None;
                self.drag_hovered_folder = None;
                self.external_drop_inactive_folder = None;
            } else if self.external_drop_active {
                // Hover ended without a drop (drag left window) or drop was already consumed.
                self.reset_external_drop_state();
            }
        }

        self.columns.poll_catalog(&self.quick_sort.buttons);
        diagnostic_frame.checkpoint("frame_async_results");
        use crate::ui::components::drag_move_confirmation_modal::mtt as drag_modal;
        let drag_keyboard = drag_modal::pending(self).map(|_| drag_modal::take_keyboard(ctx));
        // 5. Input: Keyboard shortcuts (resize borders handled by native subclass)
        let grid_picker = crate::ui::components::catalog_picker::criteria::GridPicker::pending(
            ctx,
            self.view_mode,
            self.current_folder_locked,
            crate::app::column_state::choices::scope(self),
        );
        if !is_in_size_move && grid_picker.is_none() {
            app::input::handle_input(self, ctx);
        }

        // File views also read raw navigation keys and wheel deltas without a
        // focused widget. Give cleanup first use, including its closing frame.
        let cleanup_blocks_frame = self.cleanup_state.is_open();
        if cleanup_blocks_frame {
            crate::ui::components::cleanup_modal::render_cleanup_modal(self, ctx);
        }

        // Render first so the modal owns input before any file view sees this frame.
        // Defer execution until the underlying UI has finished rendering.
        let palette_blocks_frame = self.command_palette.active;
        let folder_dialog_blocks_frame =
            self.folder_with_selection.is_some() || self.extract_all_dialog.is_some();
        let dialog_blocks_frame =
            folder_dialog_blocks_frame || self.tab_dialog.is_some() || grid_picker.is_some();
        let palette_command = if palette_blocks_frame || dialog_blocks_frame {
            let command = if self.extract_all_dialog.is_some() {
                crate::ui::components::extract_all::render(self, ctx);
                None
            } else if folder_dialog_blocks_frame {
                crate::ui::components::folder_with_selection::render(self, ctx);
                None
            } else if self.tab_dialog.is_some() {
                crate::ui::tab_bar::dialogs::render(self, ctx);
                None
            } else if let Some(picker) = grid_picker {
                picker.render(self, ctx);
                None
            } else {
                crate::ui::command_palette::render(self, ctx)
            };
            // The modal backdrop already dims the window. Disabling also halves
            // the opacity, which turns light themes gray over the cleared viewport.
            let opacity = ui.opacity();
            ui.disable();
            ui.set_opacity(opacity);
            command
        } else {
            None
        };
        if cleanup_blocks_frame || palette_blocks_frame || dialog_blocks_frame {
            crate::ui::command_palette::block_background_input(ctx);
            self.reset_external_drop_state();
        }

        use crate::ui::components::settings_window;
        let mut settings_input = self
            .navigation_state
            .show_settings_window
            .then(|| settings_window::disable_background(ui));

        // 6. Layout: Status Bar (Bottom) - its button can also open settings.
        app::layers::render_status_bar_layer(self, ui);
        if self.navigation_state.show_settings_window {
            settings_input.get_or_insert_with(|| settings_window::disable_background(ui));
            if self.external_drop_active {
                self.reset_external_drop_state();
            }
        }

        // The main tabs occupy either the caption or a separate side panel.
        app::layers::render_tab_bar_layer(self, ui);

        // The navigation row also hosts the caption when tabs are vertical.
        app::layers::render_toolbar_layer(self, ui);

        app::layers::render_quick_access_bar_layer(self, ui);

        // 8b. Layout: Command bar
        app::layers::render_secondary_toolbar_layer(self, ui);

        // Include copy/cut shortcuts and toolbar actions in this frame's feedback.
        if !is_in_size_move {
            crate::ui::clipboard_feedback::update(ctx, &self.clipboard);
        }

        // 8c. Settings backdrop (rendered BEFORE panels to block their input)
        let settings_close_from_backdrop =
            settings_input.is_some() && settings_window::render_settings_backdrop(ctx);

        diagnostic_frame.checkpoint("frame_toolbars_and_input");
        // 9. Layout: Main Panels (Sidebar, Preview, Central)
        // Keep full rendering even during move/resize so content/video stays visible and synchronized.
        let t_panels = std::time::Instant::now();
        app::panels::render_panels(self, ui, frame);
        thumbnail_wakeup::after_panels(self, ctx, t_frame_start);
        diagnostic_frame.checkpoint("frame_panels");
        let panels_ms = t_panels.elapsed().as_secs_f32() * 1000.0;
        if panels_ms > 50.0 {
            log::warn!("[PERF] Slow render_panels: {:.0}ms", panels_ms);
        }

        // 10. Operations: Context Menu (Rendering & Actions)
        if !self.global_search.active
            && !palette_blocks_frame
            && !dialog_blocks_frame
            && !cleanup_blocks_frame
        {
            app::menu_handler::handle_context_menu(self, ctx);
        }
        // Menu actions happen after the panels; publish them and repaint promptly.
        if !is_in_size_move {
            crate::ui::clipboard_feedback::update(ctx, &self.clipboard);
        }

        // 11. Operations: Resize borders (on top) - REMOVED, handled by native subclass
        // app::input::handle_resize_borders(self, ctx);

        // 12. Settings window
        self.sync_indexing_settings_status_tracking();
        self.sync_folder_size_availability();
        let settings_overlay = if let Some(input) = settings_input {
            input.restore(ctx);
            let output =
                settings_window::render_settings_window(ctx, self, settings_close_from_backdrop);
            self.navigation_state.show_settings_window = output.keep_open;
            if output.theme_changed {
                self.system_theme_dark = self.theme_mode.resolve_dark();
                self.last_system_theme_poll = std::time::Instant::now();
                crate::ui::theme::apply_theme_visuals(ctx, self.theme_mode);
                crate::ui::interface_scale::apply(ctx, self.interface_scale);
                self.save_preferences();
                self.save_preferences_async();
            }
            if output.language_changed || output.startup_date_changed {
                self.save_preferences();
                self.save_preferences_async();
            }
            if output.backend_changed {
                self.save_preferences();
                self.save_preferences_async();
            }
            if output.interpolation_changed {
                self.save_preferences();
                self.save_preferences_async();
            }
            if output.video_gpu_changed {
                self.video_gpu_preference.set_current();
                self.save_preferences();
                self.save_preferences_async();
            }
            if output.shortcuts_changed {
                self.save_shortcut_preferences();
            }
            if output.quick_access_changed {
                self.save_preferences();
                self.save_preferences_async();
            }
            if output.recycle_bin_changed {
                self.save_preferences();
                self.save_preferences_async();
            }
            if output.minimize_to_tray_changed {
                self.save_preferences();
                self.save_preferences_async();
            }
            if output.tags_changed {
                self.save_preferences();
                self.save_preferences_async();
            }
            if output.diagnostic_mode_changed {
                self.set_diagnostic_mode(self.diagnostic_mode);
            }
            if output.open_diagnostic_folder {
                self.open_diagnostic_log_folder();
            }
            if !self.navigation_state.show_settings_window {
                settings_window::finish_input(ctx);
                self.shortcut_editor.clear();
                crate::ui::fonts::selection::cancel_preview(ctx);
            }
            if let Some(enable) = output.default_file_manager_action {
                self.start_default_file_manager_action(enable);
            }
            if let Some(enable) = output.win_e_action {
                self.start_win_e_action(enable);
            }
            output.video_overlay
        } else {
            None
        };

        crate::ui::fonts::selection::finish_preview_frame(ctx);
        crate::ui::fonts::selection::flush_font_updates(ctx);

        crate::ui::components::folder_export::render(self, ctx);

        // 13. Batch Rename Modal
        if self.batch_rename_state.is_some() {
            crate::ui::components::batch_rename_modal::render_batch_rename_modal(self, ctx);
        }

        crate::ui::components::folder_group_modal::render_save_group_modal(self, ctx);

        if self.show_tag_manager {
            crate::ui::components::tag_manager_modal::render_tag_manager_modal(self, ctx);
        }

        if self.pending_tag_cascade.is_some() {
            crate::ui::components::tag_cascade_modal::render_tag_cascade_modal(self, ctx);
        }

        // Recycle Bin check and repair (scan → review → recover or delete)
        crate::ui::components::recycle_bin_repair_modal::render_recycle_bin_repair_modal(self, ctx);
        // A cleanup run owns the window: never keep an item drag alive under it.
        if self.cleanup_state.is_active() && self.is_item_dragging {
            self.cancel_item_drag();
        }

        // 14. Notifications
        let operations_over_search = crate::ui::components::copy_progress_panel::render(self, ctx)
            || folder_dialog_blocks_frame;
        app::notifications::render_notifications(self, ctx);

        // 15. Global Search Overlay
        crate::ui::global_search_overlay::render_global_search_overlay(
            self,
            ctx,
            operations_over_search,
        );

        if self.global_search.active && !operations_over_search && !cleanup_blocks_frame {
            app::menu_handler::handle_context_menu(self, ctx);
        }

        if self.pending_drag_move_confirmation.is_some() && self.is_item_dragging {
            self.cancel_item_drag();
        }
        self.cancel_stale_item_drag(ctx);
        self.apply_group_header_bulk_request(ctx);

        // Keep drag feedback on top and avoid cursor override by later widgets.
        if self.is_item_dragging
            && !self.file_panel_input_blocked_by_drag_move_confirmation()
            && !self.try_start_outbound_item_drag()
        {
            let (ctrl, shift, primary_released) = ctx.input(|i| {
                (
                    i.modifiers.ctrl,
                    i.modifiers.shift,
                    i.pointer.primary_released(),
                )
            });
            self.apply_item_drag_cursor_feedback(ctx);
            self.render_item_drag_preview(ctx, ctrl, shift);
            if primary_released {
                self.complete_item_drag(ctrl, shift);
            }
        }

        if self.pending_drag_move_confirmation.is_some() {
            if let Some(events) = drag_keyboard {
                ctx.input_mut(|input| input.events.extend(events));
            }
            crate::ui::components::drag_move_confirmation_modal::render_drag_move_confirmation_modal(
                self, ctx,
            );
        }

        // Consume external file drops (from other applications such as WinRAR/Explorer).
        // DroppedFile events arrive on the same frame that hovered_files is cleared.
        // The bridge renderers already resolved drag_target_folder via
        // update_external_drop_hover during panel rendering.
        let dropped_files: Vec<egui::DroppedFile> =
            ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
        if !dropped_files.is_empty() {
            let source_paths: Vec<PathBuf> = dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect();

            if !source_paths.is_empty() {
                // Prefer the folder under the cursor (from bridge hover tracking),
                // fall back to the inactive panel folder in dual-panel mode,
                // and finally to the current directory.
                if let Some(dest_folder) = resolve_external_drop_destination(self) {
                    log::info!(
                        "[ExternalDrop] Dropping {} file(s) into '{}'",
                        source_paths.len(),
                        dest_folder.display()
                    );
                    let hwnd = self.shell_op_hwnd();
                    let request =
                        crate::workers::file_operation_worker::FileOperationRequest::copy_batch(
                            source_paths,
                            dest_folder,
                            hwnd,
                        );
                    self.file_operation_state.file_ops_in_progress += 1;
                    if self
                        .file_operation_state
                        .file_op_sender
                        .send(request)
                        .is_err()
                    {
                        self.file_operation_state.file_ops_in_progress = self
                            .file_operation_state
                            .file_ops_in_progress
                            .saturating_sub(1);
                        log::warn!("[ExternalDrop] file operation worker channel closed");
                    }
                } else {
                    log::warn!(
                        "[ExternalDrop] No valid drop destination; ignoring {} files",
                        source_paths.len()
                    );
                }
            }
            self.reset_external_drop_state();
        }

        #[cfg(feature = "online-updates")]
        crate::ui::components::update_settings::dialog(ctx, self);
        // A discarded layout never reaches the root swapchain. Do not expose
        // its temporary window positions through the native video surface.
        if let Some(preview) = self.media_preview.as_mut().filter(|_| !ctx.will_discard()) {
            #[cfg(target_os = "windows")]
            let overlay_owner = self.native_hwnd.filter(|_| {
                preview.is_visible()
                    && !preview.is_detached()
                    && preview.get_hwnd().is_some()
                    && (settings_overlay.is_none() || self.navigation_state.show_settings_window)
            });
            #[cfg(not(target_os = "windows"))]
            let overlay_owner = None;
            let video_overlay_rects =
                crate::ui::video_overlay::current_rects(ctx, settings_overlay, overlay_owner);
            preview.set_overlay_rects(&video_overlay_rects, ctx.pixels_per_point());
        }
        crate::ui::tab_drag_preview::finish_frame(ctx);

        if let Some(command) = palette_command {
            self.execute_palette_command(command, ctx);
        }

        diagnostic_frame.checkpoint("frame_overlays_and_actions");
        // PERF: Log total frame time when slow (helps diagnose post-inactivity freezes)
        let frame_total_ms = t_frame_start.elapsed().as_secs_f32() * 1000.0;
        self.last_actual_frame_ms = frame_total_ms;

        if !self.layout.saved_is_minimized && frame_total_ms > 100.0 {
            log::warn!(
                "[PERF] SLOW FRAME: {:.0}ms total (stable_dt={:.0}ms)",
                frame_total_ms,
                frame_ms
            );
        }
        crate::ui::performance_diagnostics::record_context(self, ctx);
        crate::ui::repaint_diagnostics::record_idle_frame(self, ctx);
        diagnostic_frame.finish(self.is_loading_folder, self.items.len(), self.generation);
        self.last_ui_exit = Some(std::time::Instant::now());
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        app::lifecycle::handle_exit(self);
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }
}

fn resolve_external_drop_destination(app: &ImageViewerApp) -> Option<PathBuf> {
    let current_folder =
        if app.navigation_state.is_recycle_bin_view || app.navigation_state.is_computer_view {
            None
        } else {
            Some(PathBuf::from(&app.navigation_state.current_path))
        };

    resolve_external_drop_destination_candidates(
        app.drag_target_folder
            .as_ref()
            .map(|path| app.resolve_network_location_path(path)),
        app.external_drop_inactive_folder
            .as_ref()
            .map(|path| app.resolve_network_location_path(path)),
        current_folder,
    )
}

fn resolve_external_drop_destination_candidates(
    hovered_folder: Option<PathBuf>,
    inactive_panel_folder: Option<PathBuf>,
    current_folder: Option<PathBuf>,
) -> Option<PathBuf> {
    // Dropping onto a server container must not redirect the files into the
    // active panel when the server is displayed in the inactive panel.
    if hovered_folder
        .as_ref()
        .or(inactive_panel_folder.as_ref())
        .is_some_and(|target| {
            crate::domain::network_path::unc_server_name(&target.to_string_lossy()).is_some()
        })
    {
        return None;
    }
    hovered_folder
        .filter(|target| is_valid_external_drop_destination(target))
        .or_else(|| {
            inactive_panel_folder.filter(|target| is_valid_external_drop_destination(target))
        })
        .or_else(|| current_folder.filter(|target| is_valid_external_drop_destination(target)))
}

fn resolve_external_drop_pointer_position(
    native_client_pixels: Option<(i32, i32)>,
    egui_pointer_pos: Option<egui::Pos2>,
    pixels_per_point: f32,
) -> Option<egui::Pos2> {
    if let Some((x, y)) = native_client_pixels {
        if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
            return Some(egui::pos2(
                x as f32 / pixels_per_point,
                y as f32 / pixels_per_point,
            ));
        }
    }

    egui_pointer_pos
}

fn is_valid_external_drop_destination(target: &Path) -> bool {
    crate::app::operations::file_operation_policy::path_accepts_file_children(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_external_drop_rejects_server_background_without_retargeting() {
        let server = PathBuf::from(r"\\server");
        let share = PathBuf::from(r"\\server\share");
        let local = PathBuf::from(r"C:\Folder");
        assert_eq!(
            resolve_external_drop_destination_candidates(None, None, Some(server.clone())),
            None
        );
        assert_eq!(
            resolve_external_drop_destination_candidates(None, Some(server.clone()), Some(local)),
            None
        );
        assert_eq!(
            resolve_external_drop_destination_candidates(Some(share.clone()), Some(server), None),
            Some(share)
        );
    }

    fn idle_inputs() -> RepaintDeadlineInputs {
        RepaintDeadlineInputs {
            file_ops_in_progress: false,
            cleanup_active: false,
            clipboard_cleanup_pending: false,
            preferences_save_elapsed: None,
            drive_bitmask_check_elapsed: Some(Duration::ZERO),
            drive_info_refresh_elapsed: None,
            drive_health_wakeup_in: None,
            background_memory_monitor_active: false,
            system_theme_poll_remaining: None,
            idle_trim_wakeup_in: None,
        }
    }

    #[test]
    fn repaint_uses_earliest_pending_deadline() {
        let inputs = RepaintDeadlineInputs {
            preferences_save_elapsed: None,
            drive_bitmask_check_elapsed: Some(Duration::from_secs(1)),
            drive_info_refresh_elapsed: Some(Duration::from_millis(29_500)),
            ..idle_inputs()
        };

        assert_eq!(
            next_background_repaint(inputs),
            Some(Duration::from_millis(500))
        );
    }

    #[test]
    fn dirty_preferences_keep_the_one_second_debounce_deadline() {
        let inputs = RepaintDeadlineInputs {
            preferences_save_elapsed: Some(Duration::from_millis(250)),
            ..idle_inputs()
        };

        assert_eq!(
            next_background_repaint(inputs),
            Some(Duration::from_millis(750))
        );
    }

    #[test]
    fn file_operations_keep_the_100ms_poll_deadline() {
        let inputs = RepaintDeadlineInputs {
            file_ops_in_progress: true,
            ..idle_inputs()
        };

        assert_eq!(
            next_background_repaint(inputs),
            Some(Duration::from_millis(100))
        );
    }

    #[test]
    fn pending_clipboard_cleanup_keeps_retry_alive() {
        let inputs = RepaintDeadlineInputs {
            clipboard_cleanup_pending: true,
            ..idle_inputs()
        };

        assert_eq!(
            next_background_repaint(inputs),
            Some(Duration::from_secs(1))
        );
    }

    #[test]
    fn idle_repaint_uses_low_frequency_drive_and_theme_fallbacks() {
        let inputs = RepaintDeadlineInputs {
            drive_bitmask_check_elapsed: Some(Duration::from_secs(5)),
            system_theme_poll_remaining: Some(Duration::from_secs(10)),
            ..idle_inputs()
        };

        assert_eq!(
            next_background_repaint(inputs),
            Some(Duration::from_secs(10))
        );
    }

    #[test]
    fn idle_maintenance_does_not_restore_a_fast_polling_loop() {
        assert_eq!(
            next_background_repaint(idle_inputs()),
            Some(Duration::from_secs(30))
        );
        let inputs = RepaintDeadlineInputs {
            drive_info_refresh_elapsed: Some(Duration::ZERO),
            system_theme_poll_remaining: Some(Duration::from_secs(30)),
            ..idle_inputs()
        };
        assert_eq!(
            next_background_repaint(inputs),
            Some(Duration::from_secs(30))
        );
    }

    #[test]
    fn pending_idle_trim_schedules_a_single_earlier_wakeup() {
        let inputs = RepaintDeadlineInputs {
            idle_trim_wakeup_in: Some(Duration::from_secs(8)),
            ..idle_inputs()
        };

        assert_eq!(
            next_background_repaint(inputs),
            Some(Duration::from_secs(8))
        );
    }

    #[test]
    fn unfocused_idle_window_needs_no_timed_wakeup() {
        let inputs = RepaintDeadlineInputs {
            drive_bitmask_check_elapsed: None,
            ..idle_inputs()
        };

        assert_eq!(next_background_repaint(inputs), None);
    }

    #[test]
    fn minimized_memory_monitor_keeps_two_second_polling_alive() {
        let inputs = RepaintDeadlineInputs {
            background_memory_monitor_active: true,
            ..idle_inputs()
        };

        assert_eq!(
            next_background_repaint(inputs),
            Some(Duration::from_secs(2))
        );
    }

    #[test]
    fn minimized_state_runs_hidden_updates_even_if_viewport_reports_visible() {
        assert!(is_minimized_for_updates(true, false));
        assert!(is_minimized_for_updates(false, true));
        assert!(should_run_hidden_updates(true, true));
        assert!(should_run_hidden_updates(false, false));
        assert!(!should_run_hidden_updates(true, false));
    }

    #[test]
    fn external_drop_uses_native_cursor_position_over_stale_egui_position() {
        let position = resolve_external_drop_pointer_position(
            Some((300, 180)),
            Some(egui::pos2(12.0, 24.0)),
            1.5,
        );

        assert_eq!(position, Some(egui::pos2(200.0, 120.0)));
    }

    #[test]
    fn external_drop_falls_back_to_egui_when_native_position_is_unavailable() {
        let egui_position = egui::pos2(12.0, 24.0);
        let position = resolve_external_drop_pointer_position(None, Some(egui_position), 1.5);

        assert_eq!(position, Some(egui_position));
    }

    #[test]
    fn external_drop_prefers_hovered_subfolder_to_current_folder() {
        let subfolder = PathBuf::from("parent/subfolder");
        let current_folder = PathBuf::from("parent");

        assert_eq!(
            resolve_external_drop_destination_candidates(
                Some(subfolder.clone()),
                None,
                Some(current_folder),
            ),
            Some(subfolder)
        );
    }

    #[test]
    fn external_drop_falls_back_to_current_folder_without_hovered_subfolder() {
        let current_folder = PathBuf::from("parent");

        assert_eq!(
            resolve_external_drop_destination_candidates(None, None, Some(current_folder.clone())),
            Some(current_folder)
        );
    }

    #[test]
    fn drive_health_preload_deadline_can_request_an_earlier_repaint() {
        let inputs = RepaintDeadlineInputs {
            drive_health_wakeup_in: Some(Duration::from_millis(400)),
            ..idle_inputs()
        };

        assert_eq!(
            next_background_repaint(inputs),
            Some(Duration::from_millis(400))
        );
    }

    #[test]
    fn completed_checks_start_a_new_interval_instead_of_a_hot_loop() {
        assert_eq!(
            remaining_after_frame_check(Duration::from_secs(30), Duration::from_secs(3)),
            Duration::from_secs(3)
        );
    }

    #[test]
    fn system_theme_poll_wakes_the_idle_loop() {
        let inputs = RepaintDeadlineInputs {
            system_theme_poll_remaining: Some(Duration::from_millis(600)),
            ..idle_inputs()
        };

        assert_eq!(
            next_background_repaint(inputs),
            Some(Duration::from_millis(600))
        );
    }
}
