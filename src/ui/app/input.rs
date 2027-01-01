use crate::app::shortcuts::{ShortcutAction, ShortcutBinding};
use crate::app::ImageViewerApp;
use crate::infrastructure::windows::is_virtual_key_down;
use crate::ui::address_bar;
use crate::ui::held_keys::key_reserved;
use crate::workers::idle_warmup::IdleWarmupMessage;
use eframe::egui;

fn handle_preview_shortcut_action(app: &mut ImageViewerApp, ctx: &egui::Context) -> bool {
    // Ignore while typing/editing any text input context
    if app.renaming_state.is_some()
        || app.sidebar_renaming.is_some()
        || app.sidebar_folder_rename.is_some()
        || app.is_address_editing
        || app.global_search.active
        || ctx.egui_wants_keyboard_input()
    {
        return false;
    }

    if !app
        .shortcuts
        .is_triggered(ShortcutAction::PreviewSelected, ctx)
    {
        return false;
    }

    if !app.should_consume_space_for_selected_preview_overlay_action() {
        return false;
    }

    let _ = app.trigger_selected_preview_overlay_action();
    true
}

fn create_new_tab(app: &mut ImageViewerApp) {
    app.create_default_tab();
}

fn close_current_tab(app: &mut ImageViewerApp, _ctx: &egui::Context) {
    app.close_main_tab(app.tab_manager.active_tab);
}

// GetAsyncKeyState also sees keys held through the dismissal of a dialog.
fn action_key_down(ctx: &egui::Context, vk: i32, key: egui::Key) -> bool {
    is_virtual_key_down(vk) && !key_reserved(ctx, key)
}

fn handle_paste_shortcut(
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    text_input_active: bool,
    app_has_focus: bool,
) -> bool {
    let binding = app.shortcuts.get(ShortcutAction::Paste);
    if binding == ShortcutBinding::ctrl(egui::Key::V) {
        if !app_has_focus {
            app.paste_key_debounce = false;
            return false;
        }

        let ctrl_down = is_virtual_key_down(0x11);
        let v_down = action_key_down(ctx, 0x56, egui::Key::V);

        if ctrl_down && v_down && !app.paste_key_debounce && !text_input_active {
            app.paste_key_debounce = true;
            return true;
        }

        if !v_down {
            app.paste_key_debounce = false;
        }
        return false;
    }

    app.paste_key_debounce = false;
    !text_input_active && app.shortcuts.is_triggered(ShortcutAction::Paste, ctx)
}

fn handle_delete_permanently_shortcut(
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    text_input_active: bool,
    app_has_focus: bool,
) -> bool {
    let binding = app.shortcuts.get(ShortcutAction::DeletePermanently);
    if binding == ShortcutBinding::shift(egui::Key::Delete) {
        if !app_has_focus {
            app.delete_key_debounce = false;
            return false;
        }

        let shift_down = is_virtual_key_down(0x10);
        let del_down = action_key_down(ctx, 0x2E, egui::Key::Delete);

        if shift_down && del_down && !app.delete_key_debounce && !text_input_active {
            app.delete_key_debounce = true;
            return true;
        }

        if !del_down {
            app.delete_key_debounce = false;
        }
        return false;
    }

    app.delete_key_debounce = false;
    !text_input_active
        && app
            .shortcuts
            .is_triggered(ShortcutAction::DeletePermanently, ctx)
}

pub fn handle_input(app: &mut ImageViewerApp, ctx: &egui::Context) {
    // The compact navigation menu also remains available with the commands hidden.
    if !app.explorer_preferences.shows_traditional_command_bar()
        && super::layers::integrated_menu_owns_input(ctx)
    {
        // Tab and the arrows belong to the popup even before it renders.
        ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        if ctx.input(|input| !input.events.is_empty()) {
            record_user_activity(app);
        }
        return;
    }
    // Settings owns Space and the arrows even when the player polls the
    // hardware keys directly, before egui processes the focused control.
    if app.command_palette.active
        || app.tab_dialog.is_some()
        || app.folder_with_selection.is_some()
        || app.extract_all_dialog.is_some()
        || app.navigation_state.show_settings_window
        || crate::ui::components::shelf_dock::block_panel_shortcuts(ctx)
    {
        if ctx.input(|input| !input.events.is_empty()) {
            record_user_activity(app);
        }
        return;
    }
    if ctx.input(|input| input.viewport().focused.unwrap_or(false))
        && app.can_open_command_palette(ctx)
        && crate::ui::command_palette::consume_toggle(&app.shortcuts, ctx)
    {
        app.open_command_palette(ctx.memory(|memory| memory.focused()));
        app.last_user_activity = std::time::Instant::now();
        app.refresh_working_set_trim_blocker(false);
        let _ = app
            .file_operation_state
            .idle_warmup_sender
            .send(IdleWarmupMessage::UserActive);
        ctx.request_repaint();
        return;
    }
    if app.folder_export.is_some() {
        return;
    }
    // The cleanup modal owns the keyboard: panel shortcuts (Delete, F2, …)
    // must not act on the selection behind it.
    if app.cleanup_state.is_open() {
        return;
    }
    if crate::app::operations::tabs::transfer_pending(ctx) {
        return;
    }
    if super::interface_input::handle_interface_input(app, ctx) {
        return;
    }
    let mut user_active = false;
    if app.renaming_state.is_none()
        && app.sidebar_renaming.is_none()
        && app.sidebar_folder_rename.is_none()
        && !app.is_address_editing
        && app.batch_rename_state.is_none()
        && app.pending_drag_move_confirmation.is_none()
    {
        if app.shortcut_editor.is_capturing() {
            user_active = ctx.input(|i| {
                i.pointer.any_pressed() || i.pointer.any_click() || !i.events.is_empty()
            });

            if user_active {
                app.last_user_activity = std::time::Instant::now();
                app.refresh_working_set_trim_blocker(false);
                let _ = app
                    .file_operation_state
                    .idle_warmup_sender
                    .send(IdleWarmupMessage::UserActive);
            }
            return;
        }

        // Handle media hardware input first (overrides normal navigation when player focused)
        if handle_media_hardware_input(app, ctx) {
            app.last_user_activity = std::time::Instant::now();
            app.refresh_working_set_trim_blocker(false);
            let _ = app
                .file_operation_state
                .idle_warmup_sender
                .send(IdleWarmupMessage::UserActive);
            return;
        }

        // While the global search modal is open, keep focus/input inside it.
        // Prevent routing shortcuts/quick-search to the main file views.
        if app.global_search.active {
            if app
                .shortcuts
                .is_triggered(ShortcutAction::GlobalSearch, ctx)
            {
                app.close_global_search();
                user_active = true;
            }

            if !user_active {
                user_active = ctx.input(|i| {
                    i.pointer.any_pressed() || i.pointer.any_click() || !i.events.is_empty()
                });
            }

            if user_active {
                app.last_user_activity = std::time::Instant::now();
                app.refresh_working_set_trim_blocker(false);
                let _ = app
                    .file_operation_state
                    .idle_warmup_sender
                    .send(IdleWarmupMessage::UserActive);
            }
            return;
        }

        // The editor is rendered later. A paste, Tab or navigation key in this
        // same frame already belongs to it, even if the file view had focus.
        if app
            .shortcuts
            .consume_pressed(ShortcutAction::FocusAddressBar, ctx)
        {
            let display_override =
                app.virtual_view_display_name_for_path(&app.navigation_state.current_path);
            app.navigation_state.path_input = address_bar::editable_path(
                &app.navigation_state.current_path,
                display_override.as_deref(),
            );
            app.is_address_editing = true;
            app.show_address_history_menu = false;
            app.address_bar_focus_request = true;
            record_user_activity(app);
            return;
        }
        let type_to_search = app.explorer_preferences.type_to_search;
        if type_to_search {
            super::quick_search::focus_local_search_on_typing(app, ctx);
        }
        let text_input_active = ctx.egui_wants_keyboard_input();

        ctx.input(|i| {
            // INTERACTION MODE DETECTION
            // 1. Mouse detection (ONLY intentional actions: Click or Press)
            // CRITICAL: Do NOT detect passive mouse movement (delta) to avoid interfering with keyboard navigation
            if i.pointer.any_pressed() || i.pointer.any_click() {
                app.last_input = crate::app::state::LastInput::Mouse;
                user_active = true;
            }
            for event in &i.events {
                if matches!(
                    event,
                    egui::Event::MouseWheel { delta, .. } if *delta != egui::Vec2::ZERO
                ) {
                    user_active = true;
                }
                if let egui::Event::Key { key, pressed, .. } = event {
                    // 2. Keyboard detection (Navigation keys)
                    if *pressed {
                        user_active = true;
                        match key {
                            egui::Key::ArrowDown
                            | egui::Key::ArrowUp
                            | egui::Key::ArrowLeft
                            | egui::Key::ArrowRight
                            | egui::Key::PageDown
                            | egui::Key::PageUp
                            | egui::Key::Home
                            | egui::Key::End => {
                                app.last_input = crate::app::state::LastInput::Keyboard;
                            }
                            _ => {}
                        }
                    }
                }
            }
        });

        let app_has_focus = ctx.input(|i| i.viewport().focused.unwrap_or(false));

        if app.shortcuts.is_triggered(ShortcutAction::NewTab, ctx) {
            create_new_tab(app);
            user_active = true;
        }

        if app.shortcuts.is_triggered(ShortcutAction::CloseTab, ctx) {
            close_current_tab(app, ctx);
            user_active = true;
        }

        if app
            .shortcuts
            .consume_triggered(ShortcutAction::ReopenClosedTab, ctx)
        {
            app.reopen_closed_main_tab();
            user_active = true;
        }

        if app.shortcuts.is_triggered(ShortcutAction::NextTab, ctx) {
            app.switch_main_tab(false);
            user_active = true;
        }

        if app.shortcuts.is_triggered(ShortcutAction::PreviousTab, ctx) {
            app.switch_main_tab(true);
            user_active = true;
        }

        if app
            .shortcuts
            .consume_triggered(ShortcutAction::MoveTabLeft, ctx)
        {
            app.move_active_main_tab(true);
            user_active = true;
        }

        if app
            .shortcuts
            .consume_triggered(ShortcutAction::MoveTabRight, ctx)
        {
            app.move_active_main_tab(false);
            user_active = true;
        }

        if !text_input_active && app.shortcuts.is_triggered(ShortcutAction::SelectAll, ctx) {
            if app.select_all_current_items() {
                app.last_input = crate::app::state::LastInput::Keyboard;
            }
            user_active = true;
        }

        if !text_input_active && app.shortcuts.is_triggered(ShortcutAction::Copy, ctx) {
            app.command_copy(None);
            user_active = true;
        }

        if !text_input_active && app.shortcuts.is_triggered(ShortcutAction::Cut, ctx) {
            app.command_cut(None);
            user_active = true;
        }

        if !text_input_active
            && app
                .shortcuts
                .consume_pressed(ShortcutAction::AddToShelf, ctx)
        {
            app.command_add_to_shelf();
            user_active = true;
        }

        // Same guards as the palette: never while a modal, popup, text field
        // or shortcut capture could own the key. Once per press: a held key
        // would otherwise undo one older operation after another.
        if app.can_open_command_palette(ctx)
            && app.shortcuts.consume_pressed(ShortcutAction::Undo, ctx)
        {
            app.undo_last_operation();
            user_active = true;
        }

        if handle_paste_shortcut(app, ctx, text_input_active, app_has_focus) {
            app.command_paste(None);
            user_active = true;
        }

        if !text_input_active && app.shortcuts.is_triggered(ShortcutAction::Rename, ctx) {
            if app.multi_selection.len() > 1 {
                app.begin_batch_rename();
                user_active = true;
            } else if let Some(idx) = app.selected_item {
                app.begin_rename_item(idx);
                user_active = true;
            } else if let Some(path) = app.selected_file.as_ref().map(|item| item.path.clone()) {
                user_active = app.begin_rename_path(&path);
            }
        }

        if !text_input_active && app.shortcuts.is_triggered(ShortcutAction::Delete, ctx) {
            app.delete_with_shell_for_idx(None);
            user_active = true;
        }

        if handle_delete_permanently_shortcut(app, ctx, text_input_active, app_has_focus) {
            app.delete_permanently_for_idx(None);
            user_active = true;
        }

        if !text_input_active && app.shortcuts.is_triggered(ShortcutAction::Properties, ctx) {
            app.show_properties_for_idx(None);
            user_active = true;
        }

        // F5 = Refresh (always, even in dual panel mode)
        if app.shortcuts.is_triggered(ShortcutAction::Refresh, ctx) {
            app.trigger_manual_refresh();
            user_active = true;
        }

        if !text_input_active && app_has_focus {
            user_active |= super::view_mode_input::handle_view_mode_input(app, ctx);
        }

        if app
            .shortcuts
            .is_triggered(ShortcutAction::CreateFolder, ctx)
            && app.can_create_folder_in_current_location()
        {
            app.create_new_folder();
            user_active = true;
        }

        if app
            .shortcuts
            .is_triggered(ShortcutAction::GlobalSearch, ctx)
        {
            app.toggle_global_search();
            user_active = true;
        }

        // ── DUAL PANEL SHORTCUTS ──
        // Tab (no modifiers) = switch active panel when dual panel is enabled
        if super::dual_panel_input::consume_panel_tab(
            ctx,
            app.dual_panel_enabled && !app.command_palette_blocked(),
        ) {
            app.dual_panel_switch_active();
            user_active = true;
        }

        if !text_input_active {
            // F6 = move selected to other panel (dual panel only)
            if app.dual_panel_enabled {
                let f6_pressed =
                    ctx.input(|i| {
                        i.events.iter().any(|e| matches!(
                        e,
                        egui::Event::Key { key: egui::Key::F6, pressed: true, modifiers, .. }
                        if !modifiers.ctrl && !modifiers.alt && !modifiers.shift
                    ))
                    });
                if f6_pressed {
                    app.dual_panel_move_to_other();
                    user_active = true;
                }
            }
        }

        if !type_to_search {
            user_active |= super::quick_search::handle_backspace(app, ctx);
        }
        user_active |=
            super::navigation_input::handle_navigation_input(app, ctx, text_input_active);

        if handle_preview_shortcut_action(app, ctx) {
            user_active = true;
        } else if !type_to_search {
            super::quick_search::handle_quick_search(app, ctx);
        }
    } else if app.pending_drag_move_confirmation.is_some() && app.batch_rename_state.is_none() {
        if crate::ui::components::drag_move_confirmation_modal::consume_escape(ctx) {
            app.cancel_pending_drag_move();
            user_active = true;
        }
    } else if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        // Batch Rename handles Escape itself so its popups can close first.
        if app.batch_rename_state.is_none() {
            if app.sidebar_folder_rename.is_some() {
                app.cancel_sidebar_folder_rename();
            } else {
                app.renaming_state = None;
                app.focus_rename = false;
            }
        }
        user_active = true;
    }
    if user_active {
        record_user_activity(app);
    }
}

fn record_user_activity(app: &mut ImageViewerApp) {
    app.last_user_activity = std::time::Instant::now();
    app.refresh_working_set_trim_blocker(false);
    let _ = app
        .file_operation_state
        .idle_warmup_sender
        .send(IdleWarmupMessage::UserActive);
}

fn handle_media_hardware_input(app: &mut ImageViewerApp, ctx: &egui::Context) -> bool {
    // Check focus and mode first
    if !app.is_media_keyboard_focused() {
        return false;
    }

    let preview = if let Some(p) = &mut app.media_preview {
        p
    } else {
        return false;
    };

    // Condition 3: Debounce (200ms)
    if app.last_media_key_press.elapsed() < std::time::Duration::from_millis(200) {
        return false;
    }

    // Detect keys via hardware-level check (AsyncKeyState).
    // Only when our window has OS focus — GetAsyncKeyState reads global state.
    let app_has_focus = ctx.input(|i| i.viewport().focused.unwrap_or(false));
    if !app_has_focus {
        return false;
    }

    let mut consumed = false;
    let mut new_session_vol: Option<f32> = None;
    // VK_SPACE = 0x20, VK_UP = 0x26, VK_DOWN = 0x28, VK_RIGHT = 0x27, VK_LEFT = 0x25
    // VK_CTRL = 0x11, VK_SHIFT = 0x10, VK_U = 0x55, VK_A = 0x41
    let ctrl_down = is_virtual_key_down(0x11);
    let shift_down = is_virtual_key_down(0x10);
    let u_down = action_key_down(ctx, 0x55, egui::Key::U);
    let a_down = action_key_down(ctx, 0x41, egui::Key::A);

    if ctrl_down && shift_down && u_down && preview.is_rtx_supported() {
        match preview.toggle_vsr() {
            Ok(_) => {
                let vsr_on = preview.is_vsr_enabled();
                let msg = if vsr_on {
                    "NVIDIA VSR: ON"
                } else {
                    "NVIDIA VSR: OFF"
                };
                preview.show_osd(msg, 2000);
                consumed = true;
            }
            Err(e) => {
                log::error!("toggling VSR (Ctrl+Shift+U): {}", e);
            }
        }
    } else if ctrl_down && shift_down && a_down {
        preview.toggle_audio_normalizer();
        let normalizer_on = preview.is_audio_normalizer_enabled();
        let msg = if normalizer_on {
            "Audio Normalizer: ON"
        } else {
            "Audio Normalizer: OFF"
        };
        preview.show_osd(msg, 2000);
        consumed = true;
    } else if action_key_down(ctx, 0x20, egui::Key::Space) {
        preview.toggle_play();
        consumed = true;
    } else if action_key_down(ctx, 0x26, egui::Key::ArrowUp) {
        let vol = preview.get_video_state().map(|s| s.volume).unwrap_or(1.0);
        let new_vol = (vol + 0.05).min(1.0);
        preview.set_volume(new_vol);
        new_session_vol = Some(new_vol);
        let msg = format!("Volume: {}%", (new_vol * 100.0).round() as i32);
        preview.show_osd(&msg, 2000);
        consumed = true;
    } else if action_key_down(ctx, 0x28, egui::Key::ArrowDown) {
        let vol = preview.get_video_state().map(|s| s.volume).unwrap_or(1.0);
        let new_vol = (vol - 0.05).max(0.0);
        preview.set_volume(new_vol);
        new_session_vol = Some(new_vol);
        let msg = format!("Volume: {}%", (new_vol * 100.0).round() as i32);
        preview.show_osd(&msg, 2000);
        consumed = true;
    } else if action_key_down(ctx, 0x27, egui::Key::ArrowRight) {
        let state = preview.get_video_state();
        let current = state.as_ref().map(|s| s.current_time).unwrap_or(0.0);
        let duration = state.as_ref().map(|s| s.duration).unwrap_or(0.0);
        preview.seek_relative(5.0);
        let new_time = if duration > 0.0 {
            (current + 5.0).min(duration)
        } else {
            current + 5.0
        };
        let msg = if duration > 0.0 {
            format!(
                "{} / {}",
                crate::ui::components::media_preview::format_time(new_time),
                crate::ui::components::media_preview::format_time(duration)
            )
        } else {
            crate::ui::components::media_preview::format_time(new_time)
        };
        preview.show_osd(&msg, 2000);
        consumed = true;
    } else if action_key_down(ctx, 0x25, egui::Key::ArrowLeft) {
        let state = preview.get_video_state();
        let current = state.as_ref().map(|s| s.current_time).unwrap_or(0.0);
        let duration = state.as_ref().map(|s| s.duration).unwrap_or(0.0);
        preview.seek_relative(-5.0);
        let new_time = (current - 5.0).max(0.0);
        let msg = if duration > 0.0 {
            format!(
                "{} / {}",
                crate::ui::components::media_preview::format_time(new_time),
                crate::ui::components::media_preview::format_time(duration)
            )
        } else {
            crate::ui::components::media_preview::format_time(new_time)
        };
        preview.show_osd(&msg, 2000);
        consumed = true;
    }

    if let Some(vol) = new_session_vol {
        app.session_volume = vol;
    }
    if consumed {
        app.last_media_key_press = std::time::Instant::now();
        ctx.request_repaint();
    }
    consumed
}
