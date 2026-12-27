use crate::app::ImageViewerApp;
use eframe::egui;
use rust_i18n::t;
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod background_actions;
mod folder_tabs;

fn is_cloud_files_pin_text(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    lower.contains("always keep on this device")
        || lower.contains("sempre manter neste dispositivo")
        || lower.contains("всегда хранить на этом устройстве")
}

fn is_cloud_files_free_text(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    lower.contains("free up space")
        || lower.contains("liberar espaço")
        || lower.contains("освободить место")
}

fn cloud_files_pin_command_from_text(
    text: &str,
) -> Option<crate::infrastructure::onedrive::PinCommand> {
    if is_cloud_files_pin_text(text) {
        Some(crate::infrastructure::onedrive::PinCommand::AlwaysKeepOnDevice)
    } else if is_cloud_files_free_text(text) {
        Some(crate::infrastructure::onedrive::PinCommand::FreeUpSpace)
    } else {
        None
    }
}

fn find_menu_item_text_by_id(
    items: &[crate::application::context_menu::ContextMenuItem],
    id: i32,
) -> Option<&str> {
    for item in items {
        if item.id == id {
            return Some(item.text.as_str());
        }

        if let Some(text) = find_menu_item_text_by_id(&item.sub_items, id) {
            return Some(text);
        }
    }

    None
}

fn find_menu_item_command_by_id(
    items: &[crate::application::context_menu::ContextMenuItem],
    id: i32,
) -> Option<&str> {
    for item in items {
        if item.id == id {
            return item.command_string.as_deref();
        }

        if let Some(command) = find_menu_item_command_by_id(&item.sub_items, id) {
            return Some(command);
        }
    }

    None
}

fn primary_context_target(
    context_menu: &crate::application::context_menu::ContextMenuState,
) -> Option<(&Path, bool)> {
    let path = context_menu.target_paths.first()?.as_path();
    let is_directory = context_menu
        .primary_is_directory
        .unwrap_or_else(|| crate::infrastructure::windows::is_drive_root_path(path));
    Some((path, is_directory))
}

fn should_batch_rename_context_targets(
    context_menu: &crate::application::context_menu::ContextMenuState,
) -> bool {
    context_menu.origin == crate::application::context_menu::ContextMenuOrigin::FileView
        && context_menu.target_paths.len() > 1
}

fn run_in_context_panel<R>(
    app: &mut ImageViewerApp,
    origin_panel_is_left: Option<bool>,
    action: impl FnOnce(&mut ImageViewerApp) -> R,
) -> Option<R> {
    let active_is_left = app.dual_panel_active == crate::app::dual_panel::ActivePanel::Left;
    let origin_is_inactive = context_origin_is_inactive(origin_panel_is_left, active_is_left);
    if origin_is_inactive {
        app.with_inactive_panel(action)
    } else {
        Some(action(app))
    }
}

fn context_origin_is_inactive(origin_panel_is_left: Option<bool>, active_is_left: bool) -> bool {
    origin_panel_is_left.is_some_and(|origin_is_left| origin_is_left != active_is_left)
}

fn context_origin_panel(
    origin_panel_is_left: Option<bool>,
    active_panel: crate::app::dual_panel::ActivePanel,
) -> crate::app::dual_panel::ActivePanel {
    match origin_panel_is_left {
        Some(true) => crate::app::dual_panel::ActivePanel::Left,
        Some(false) => crate::app::dual_panel::ActivePanel::Right,
        None => active_panel,
    }
}

fn apply_cloud_files_pin(
    app: &mut ImageViewerApp,
    target_paths: &[PathBuf],
    command: crate::infrastructure::onedrive::PinCommand,
) {
    let paths = target_paths.to_vec();
    let ui_ctx = app.ui_ctx.clone();
    let reload_flag = Arc::clone(&app.onedrive_pin_reload_pending);
    let dir_cache = Arc::clone(&app.directory_cache);
    let dirty_reg = Arc::clone(&app.directory_dirty_registry);
    let current_dir = PathBuf::from(&app.navigation_state.current_path);

    // Run the blocking attrib commands on a background thread.
    std::thread::spawn(move || {
        for path in &paths {
            if let Err(e) = crate::infrastructure::onedrive::set_pin_state(path, command) {
                log::warn!(
                    "[CloudFiles] Failed to apply pin command {:?} to {:?}: {}",
                    command,
                    path,
                    e
                );
            }
        }
        // Invalidate caches AFTER attrib finishes so the next read gets fresh data.
        dir_cache.invalidate(&current_dir);
        for path in &paths {
            dir_cache.invalidate(path);
            dir_cache.invalidate_children(path);
            dirty_reg.mark_dirty(path);
        }
        dirty_reg.mark_dirty(&current_dir);
        // Signal the UI thread to reload the folder.
        reload_flag.store(true, std::sync::atomic::Ordering::Release);
        ui_ctx.request_repaint();
    });
}

pub fn handle_context_menu(app: &mut ImageViewerApp, ctx: &egui::Context) {
    // 1. Render the menu (ui construction)
    let mut context_menu = std::mem::take(&mut app.context_menu);

    super::delete_feedback::update_menu_labels(
        &mut context_menu.items,
        ctx.input(|input| input.modifiers.shift),
        &app.shortcuts,
    );

    let _ = crate::ui::context_menu::render_context_menu(
        ctx,
        &mut context_menu,
        &mut app.svg_icon_manager,
    );

    // 2. Handle lazy load request
    if let Some(id) = context_menu.pending_load_item.take() {
        app.context_menu = context_menu;
        app.handle_lazy_submenu_load(ctx, id);
        context_menu = std::mem::take(&mut app.context_menu);
    }

    // 3. Handle selected command before putting state back
    // CRITICAL: std::mem::take cleared app.context_menu, so internal commands
    // that call app.context_target_paths() would find empty target_paths and
    // fall back to selected_item/selected_file (wrong target). Restore them.
    app.context_menu
        .target_paths
        .clone_from(&context_menu.target_paths);
    app.context_menu
        .operation_directory
        .clone_from(&context_menu.operation_directory);
    app.context_menu.origin = context_menu.origin;
    app.context_menu.primary_is_directory = context_menu.primary_is_directory;
    app.context_menu.origin_panel_is_left = context_menu.origin_panel_is_left;
    app.context_menu
        .sidebar_folder_target
        .clone_from(&context_menu.sidebar_folder_target);

    if let Some(id) = context_menu.selected_command_id.take() {
        let selected_command =
            find_menu_item_command_by_id(&context_menu.items, id).map(str::to_owned);
        if selected_command.as_deref()
            == Some(crate::application::context_menu::EXTRACT_ALL_PENDING_COMMAND)
        {
            // Keep the selection and worker alive until QueryContextMenu returns the
            // positive command ID assigned by the Shell extension.
            let started_at = *context_menu
                .extract_all_pending_since
                .get_or_insert_with(std::time::Instant::now);
            if started_at.elapsed() >= std::time::Duration::from_secs(10) {
                app.notifications
                    .warning(t!("context_menu.shell_menu_error").to_string());
                context_menu.close();
                app.context_menu = context_menu;
                app.invalidate_context_menu_workers();
                return;
            }
            context_menu.selected_command_id = Some(id);
            app.context_menu = context_menu;
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
            return;
        }
        let is_open_with_handler = selected_command
            .as_deref()
            .and_then(crate::infrastructure::open_with_worker::handler_id_from_command)
            .is_some();
        if is_open_with_handler {
            app.pending_open_with_invocation_id.store(
                app.shell_menu_request_id,
                std::sync::atomic::Ordering::Release,
            );
        } else if id > 0 {
            app.pending_shell_menu_invocation_id.store(
                app.shell_menu_request_id,
                std::sync::atomic::Ordering::Release,
            );
        }
        app.supersede_context_menu_background_work();
        app.context_menu_workers_active = false;
        // Obsolete extraction/submenu responses are discarded by request ID. A queued Shell
        // invocation below re-enables this flag until its terminal response arrives.
        app.shell_menu_loading = false;
        if !is_open_with_handler {
            let _ = app
                .open_with_control_tx
                .try_send(crate::infrastructure::open_with_worker::OpenWithRequest::Cancel);
            app.open_with_loading = false;
        }

        if id > 0 {
            // Shell command
            let selected_shell_item_text = find_menu_item_text_by_id(&context_menu.items, id);

            let direct_cloud_files_pin_command =
                selected_shell_item_text.and_then(cloud_files_pin_command_from_text);

            if let Some(command) = direct_cloud_files_pin_command {
                let is_cloud_target = context_menu.target_paths.iter().any(|path| {
                    crate::infrastructure::onedrive::is_cloud_files_pin_capable_path(path)
                });

                if is_cloud_target {
                    app.pending_shell_menu_invocation_id
                        .store(0, std::sync::atomic::Ordering::Release);
                    let _ = app.shell_menu_control_tx.try_send(
                        crate::infrastructure::shell_menu_worker::ShellMenuRequest::Cancel {
                            request_id: app.shell_menu_request_id,
                        },
                    );
                    apply_cloud_files_pin(app, &context_menu.target_paths, command);
                    context_menu.close();
                    app.context_menu = context_menu;
                    return;
                }
            }

            // Handle "Open with" natively — ShellExecuteExW with "openas" is more
            // reliable than IContextMenu::InvokeCommand for this specific verb.
            let is_open_with = crate::application::context_menu::is_generic_open_with_command(
                selected_command.as_deref(),
                selected_shell_item_text.unwrap_or_default(),
            );
            if is_open_with {
                app.pending_shell_menu_invocation_id
                    .store(0, std::sync::atomic::Ordering::Release);
                let _ = app.shell_menu_control_tx.try_send(
                    crate::infrastructure::shell_menu_worker::ShellMenuRequest::Cancel {
                        request_id: app.shell_menu_request_id,
                    },
                );
                if let Some(path) = context_menu.target_paths.first() {
                    if let Some(hwnd) = app.native_hwnd {
                        if let Err(e) =
                            crate::application::file_operations::open_with_dialog(path, Some(hwnd))
                        {
                            log::warn!("Open with dialog failed for '{}': {}", path.display(), e);
                        }
                    }
                }
                context_menu.close();
                app.context_menu = context_menu;
                return;
            }

            if let Some(hwnd) = app.native_hwnd {
                // Dispatch to the worker thread — no blocking on the UI thread.
                let sent = app
                    .shell_menu_control_tx
                    .try_send(
                        crate::infrastructure::shell_menu_worker::ShellMenuRequest::Invoke {
                            request_id: app.shell_menu_request_id,
                            command_id: id as u32,
                            menu_x: context_menu.position.x as i32,
                            menu_y: context_menu.position.y as i32,
                            hwnd_isize: hwnd.0 as isize,
                        },
                    )
                    .is_ok();
                if sent
                    && context_menu.origin
                        == crate::application::context_menu::ContextMenuOrigin::GlobalSearch
                {
                    app.global_search.shell_refresh_request_id = Some(app.shell_menu_request_id);
                }
                app.shell_menu_loading = sent;
                if !sent {
                    app.pending_shell_menu_invocation_id
                        .store(0, std::sync::atomic::Ordering::Release);
                    log::warn!(
                        "Shell command {} was not queued because the worker queue is full or disconnected",
                        id
                    );
                }

                // Cloud Files pin fallback: apply the managed command in addition to
                // the shell invoke (some shell extensions fire silently).
                if let Some(text) = selected_shell_item_text {
                    if let Some(command) = cloud_files_pin_command_from_text(text) {
                        if context_menu.target_paths.iter().any(|path| {
                            crate::infrastructure::onedrive::is_cloud_files_pin_capable_path(path)
                        }) {
                            apply_cloud_files_pin(app, &context_menu.target_paths, command);
                        }
                    }
                }
            }
        } else {
            // Internal command handled via trait
            let _ = app.shell_menu_control_tx.try_send(
                crate::infrastructure::shell_menu_worker::ShellMenuRequest::Cancel {
                    request_id: app.shell_menu_request_id,
                },
            );
            if let Some(command) = selected_command.as_deref() {
                if background_actions::handle(app, &context_menu, command) {
                    context_menu.close();
                    app.context_menu = context_menu;
                    return;
                }
                if command == "network_location_expand" {
                    if let Some(path) = context_menu.target_paths.first() {
                        let destination = app.resolve_network_location_path(path);
                        app.sidebar_tree.toggle_expand(&destination);
                    }
                    context_menu.close();
                    app.context_menu = context_menu;
                    return;
                }
                if command == "add_network_location" {
                    app.start_network_location_wizard();
                    context_menu.close();
                    app.context_menu = context_menu;
                    return;
                }
                if command == "map_network_drive" || command == "disconnect_network_drive" {
                    if command == "map_network_drive" {
                        app.start_network_drive_dialog(None);
                    } else if let Some(path) = context_menu.target_paths.first() {
                        app.start_network_drive_dialog(Some(path.to_string_lossy().into_owned()));
                    }
                    context_menu.close();
                    app.context_menu = context_menu;
                    return;
                }
                if let Some(handler_id) =
                    crate::infrastructure::open_with_worker::handler_id_from_command(command)
                {
                    let sent = app
                        .open_with_control_tx
                        .try_send(
                            crate::infrastructure::open_with_worker::OpenWithRequest::Invoke {
                                request_id: app.shell_menu_request_id,
                                handler_id,
                            },
                        )
                        .is_ok();
                    app.open_with_loading = sent;
                    if !sent {
                        app.pending_open_with_invocation_id
                            .store(0, std::sync::atomic::Ordering::Release);
                        log::warn!(
                            "Open with handler {} was not queued because the worker queue is full or disconnected",
                            handler_id
                        );
                        if let (Some(path), Some(hwnd)) =
                            (context_menu.target_paths.first(), app.native_hwnd)
                        {
                            let _ = crate::application::file_operations::open_with_dialog(
                                path,
                                Some(hwnd),
                            );
                        }
                    }
                    context_menu.close();
                    app.context_menu = context_menu;
                    return;
                }
                if command == crate::infrastructure::open_with_worker::OPEN_WITH_DIALOG_COMMAND {
                    if let (Some(path), Some(hwnd)) =
                        (context_menu.target_paths.first(), app.native_hwnd)
                    {
                        if let Err(error) =
                            crate::application::file_operations::open_with_dialog(path, Some(hwnd))
                        {
                            log::warn!(
                                "Open with dialog failed for '{}': {}",
                                path.display(),
                                error
                            );
                        }
                    }
                    context_menu.close();
                    app.context_menu = context_menu;
                    return;
                }
                if let Some(tag_id_raw) = command.strip_prefix("tag_toggle:") {
                    if let Ok(tag_id) = tag_id_raw.parse::<i64>() {
                        app.request_tag_toggle(&context_menu.target_paths, tag_id);
                    }
                    context_menu.close();
                    app.context_menu = context_menu;
                    return;
                }
                if command == "tag_manage" {
                    if context_menu.origin
                        == crate::application::context_menu::ContextMenuOrigin::GlobalSearch
                    {
                        app.close_global_search();
                    }
                    app.show_tag_manager = true;
                    context_menu.close();
                    app.context_menu = context_menu;
                    return;
                }
                if let Some(value) = command.strip_prefix("group:") {
                    let mode = crate::domain::file_entry::GroupMode::from_preference(value);
                    let origin_panel = context_menu.origin_panel_is_left;
                    run_in_context_panel(app, origin_panel, move |app| {
                        if app.current_folder_locked || app.navigation_state.is_computer_view {
                            return;
                        }
                        app.group_mode = mode;
                        app.group_mode_normal = mode;
                        app.rebuild_group_projection();
                        app.scroll_offset_y = 0.0;
                        app.scroll_offset_x = 0.0;
                        app.save_preferences();
                    });
                    context_menu.close();
                    app.context_menu = context_menu;
                    return;
                }
                if let Some(value) = command.strip_prefix("group_direction:") {
                    let descending = value == "descending";
                    let origin_panel = context_menu.origin_panel_is_left;
                    run_in_context_panel(app, origin_panel, move |app| {
                        if app.current_folder_locked || app.navigation_state.is_computer_view {
                            return;
                        }
                        app.group_descending = descending;
                        app.group_descending_normal = descending;
                        app.rebuild_group_projection();
                        app.save_preferences();
                    });
                    context_menu.close();
                    app.context_menu = context_menu;
                    return;
                }
                if let Some(format) = command.strip_prefix("compress:").and_then(
                    crate::infrastructure::archive_create::CompressionFormat::from_command,
                ) {
                    app.begin_compression(&context_menu.target_paths, format);
                    context_menu.close();
                    app.context_menu = context_menu;
                    return;
                }
                if let Some(format) = command
                    .strip_prefix("convert:")
                    .and_then(crate::image_viewer::loader::ExportImageFormat::from_command)
                {
                    app.begin_image_conversion(&context_menu.target_paths, format);
                    context_menu.close();
                    app.context_menu = context_menu;
                    return;
                }
            }
            match id {
                -1 => {
                    let target = context_menu
                        .target_paths
                        .first()
                        .cloned()
                        .unwrap_or_else(|| PathBuf::from(&app.navigation_state.current_path));
                    let origin_panel = context_menu.origin_panel_is_left;
                    run_in_context_panel(app, origin_panel, move |app| {
                        app.create_new_folder_at(&target);
                    });
                }
                -2 | -31 => app.copy_paths_to_clipboard(&context_menu.target_paths),
                -3 | -30 => app.cut_paths_to_clipboard(&context_menu.target_paths),
                -4 | -32 => app.command_paste(None),
                -5 | -33 => {
                    if should_batch_rename_context_targets(&context_menu) {
                        let origin_panel = context_menu.origin_panel_is_left;
                        run_in_context_panel(app, origin_panel, |app| {
                            app.begin_batch_rename();
                        });
                    } else if let Some(path) = context_menu.target_paths.first().cloned() {
                        if context_menu.origin
                            == crate::application::context_menu::ContextMenuOrigin::GlobalSearch
                        {
                            if let Some(source_index) =
                                app.global_search.index_of_path(path.as_path())
                            {
                                app.global_search.select_single_result(source_index);
                                crate::ui::global_search_overlay::actions::begin_search_result_rename(
                                    app,
                                    source_index,
                                );
                            }
                        } else if context_menu.origin
                            == crate::application::context_menu::ContextMenuOrigin::SidebarTree
                            && !crate::infrastructure::windows::is_drive_root_path(&path)
                        {
                            app.begin_sidebar_folder_rename(&path);
                        } else if crate::infrastructure::windows::is_drive_root_path(&path) {
                            // Inline rename in sidebar — don't navigate to Este Computador
                            let drive_path_str = path.to_string_lossy();
                            let current_label =
                                crate::infrastructure::windows::get_volume_label_raw(
                                    drive_path_str.as_ref(),
                                )
                                .unwrap_or_default();
                            app.sidebar_renaming =
                                Some((drive_path_str.into_owned(), current_label));
                            app.sidebar_rename_focus = true;
                        } else {
                            let origin_panel = context_menu.origin_panel_is_left;
                            run_in_context_panel(app, origin_panel, move |app| {
                                app.begin_rename_path(&path);
                            });
                        }
                    }
                }
                -6 | -34 => {
                    if !context_menu.target_paths.is_empty() {
                        if context_menu.origin
                            == crate::application::context_menu::ContextMenuOrigin::GlobalSearch
                        {
                            app.delete_global_search_paths(
                                &context_menu.target_paths,
                                ctx.input(|input| input.modifiers.shift),
                            );
                        } else if ctx.input(|input| input.modifiers.shift) {
                            app.delete_permanently_for_paths(&context_menu.target_paths);
                        } else {
                            app.delete_with_shell_for_paths(&context_menu.target_paths);
                        }
                    }
                }
                -92 => app.move_paths_to_folder(&context_menu.target_paths),
                -93 => app.add_paths_to_shelf(context_menu.target_paths.clone()),
                -94 => app.prompt_folder_with_selection(&context_menu.target_paths),
                -20 | crate::application::context_menu::OPEN_IN_MTT_ID => {
                    let ctrl = ctx.input(|input| input.modifiers.ctrl);
                    if context_menu.target_paths.len() > 1
                        || (ctrl
                            && primary_context_target(&context_menu)
                                .is_some_and(|(_, directory)| directory))
                    {
                        folder_tabs::open(app, &context_menu, ctrl);
                    } else if let Some((path, is_directory)) = primary_context_target(&context_menu)
                    {
                        let path = path.to_path_buf();
                        if context_menu.origin
                            == crate::application::context_menu::ContextMenuOrigin::GlobalSearch
                        {
                            crate::ui::global_search_overlay::actions::open_file_with_default(
                                app,
                                path.to_string_lossy().as_ref(),
                                is_directory,
                            );
                        } else if is_directory
                            || app
                                .tab_preferences
                                .archive_activation_candidate(&path.to_string_lossy())
                        {
                            let target = path.to_string_lossy();
                            let target = target.into_owned();
                            let origin_panel = context_menu.origin_panel_is_left;
                            // "Open in MTT" always browses; plain "Open" honors
                            // the archive opening preference.
                            let explicit_open = id == -20;
                            run_in_context_panel(app, origin_panel, move |app| {
                                if explicit_open {
                                    app.open_location_explicitly(&target);
                                } else {
                                    app.activate_location(&target);
                                }
                            });
                        } else {
                            app.open_with_shell_guarded(&path);
                        }
                    }
                }
                -21 => {
                    folder_tabs::open(app, &context_menu, ctx.input(|input| input.modifiers.ctrl));
                }
                -22 => {
                    if let Some(path) = context_menu.target_paths.first().cloned() {
                        if app.global_search.active {
                            // Closes the overlay and selects the item in its folder.
                            crate::ui::global_search_overlay::actions::activate_search_result(
                                app,
                                &path.to_string_lossy(),
                                false,
                            );
                        } else {
                            let origin_panel = context_menu.origin_panel_is_left;
                            run_in_context_panel(app, origin_panel, move |app| {
                                app.open_item_location(&path);
                            });
                        }
                    }
                }
                -24 => app.copy_paths_as_text_to_clipboard(&context_menu.target_paths),
                -26 => {
                    if let Some(path) = context_menu.target_paths.first() {
                        let destination = context_menu
                            .operation_directory
                            .clone()
                            .unwrap_or_else(|| PathBuf::from(&app.navigation_state.current_path));
                        let target = app.resolve_network_location_path(path);
                        if app.create_shortcut_with_feedback(&target, &destination) {
                            let origin_panel = context_menu.origin_panel_is_left;
                            run_in_context_panel(app, origin_panel, |app| {
                                if app.in_inactive_panel_context {
                                    app.loaded_path.clear();
                                    app.load_folder_for_inactive();
                                } else {
                                    app.load_folder(false);
                                }
                            });
                        }
                    }
                }
                -28 => app.show_properties_for_idx(None),
                -50 | -52 => {
                    if !context_menu.target_paths.is_empty() {
                        app.restore_from_recycle_bin(&context_menu.target_paths);
                    }
                }
                -51 | -53 => {
                    if !context_menu.target_paths.is_empty() {
                        app.delete_permanently(&context_menu.target_paths);
                    }
                }
                -54 => app.empty_recycle_bin(),
                -55 => app.start_recycle_bin_repair(),
                -60 => {
                    // L-12: .to_string() breaks the Cow borrow before the mutable call
                    let path = context_menu
                        .target_paths
                        .first()
                        .and_then(|p| p.to_str())
                        .map(|s| s.to_string());
                    if let Some(path) = path {
                        app.pin_folder(&path);
                    }
                }
                -61 => {
                    let path = context_menu
                        .target_paths
                        .first()
                        .and_then(|p| p.to_str())
                        .map(|s| s.to_string());
                    if let Some(path) = path {
                        app.unpin_folder(&path);
                    }
                }
                // Cloud Files: "Always keep on this device"
                -70 => {
                    apply_cloud_files_pin(
                        app,
                        &context_menu.target_paths,
                        crate::infrastructure::onedrive::PinCommand::AlwaysKeepOnDevice,
                    );
                }
                // Cloud Files: "Free up space"
                -71 => {
                    apply_cloud_files_pin(
                        app,
                        &context_menu.target_paths,
                        crate::infrastructure::onedrive::PinCommand::FreeUpSpace,
                    );
                }
                -80 => {
                    if let Some(path) = context_menu.target_paths.first() {
                        crate::infrastructure::windows::terminal_launch::open_terminal_at(
                            &app.resolve_network_location_path(path),
                        );
                    }
                }
                -81 => {
                    if let Some(path) = context_menu.target_paths.first() {
                        crate::infrastructure::windows::terminal_launch::open_terminal_admin_at(
                            &app.resolve_network_location_path(path),
                        );
                    }
                }
                -82 => {
                    if let Some(path) = context_menu.target_paths.first().cloned() {
                        app.open_optical_disc_in_standalone_player(path);
                    }
                }
                -83 => {
                    if let Some(path) = context_menu.target_paths.first() {
                        if let Some(letter) = path
                            .to_string_lossy()
                            .chars()
                            .next()
                            .filter(|c| c.is_ascii_alphabetic())
                        {
                            app.open_disk_analysis(letter.to_ascii_uppercase());
                        }
                    }
                }
                -85 => {
                    if let Some(path) = context_menu.target_paths.first().cloned() {
                        app.open_cleanup_modal(path);
                    }
                }
                -90 => {}
                // "Compress" submenu parent — leaf items dispatch via "compress:" command
                -102 => {}
                -91 => {
                    if context_menu.origin
                        == crate::application::context_menu::ContextMenuOrigin::GlobalSearch
                    {
                        app.close_global_search();
                    }
                    app.show_tag_manager = true;
                }
                _ => {}
            }
        }
        if id > 0 && app.native_hwnd.is_none() {
            app.pending_shell_menu_invocation_id
                .store(0, std::sync::atomic::Ordering::Release);
        }
        context_menu.close();
    } else if !context_menu.is_open && app.context_menu_workers_active {
        // Menu was dismissed without any command being invoked (Escape / click outside).
        app.invalidate_context_menu_workers();
    }
    app.context_menu = context_menu;
}

#[cfg(test)]
mod tests {
    use super::{
        context_origin_is_inactive, context_origin_panel, primary_context_target,
        should_batch_rename_context_targets,
    };
    use crate::application::context_menu::{ContextMenuOrigin, ContextMenuState};
    use std::path::PathBuf;

    #[test]
    fn primary_context_target_uses_captured_path_metadata() {
        let mut context_menu = ContextMenuState::default();
        context_menu.item_index = Some(99);
        context_menu.target_paths = vec![PathBuf::from(r"C:\inactive\folder")];
        context_menu.primary_is_directory = Some(true);

        let (path, is_directory) = primary_context_target(&context_menu).unwrap();
        assert_eq!(path, std::path::Path::new(r"C:\inactive\folder"));
        assert!(is_directory);
    }

    #[test]
    fn context_menu_batches_rename_only_for_multiple_file_view_targets() {
        let mut context_menu = ContextMenuState::default();
        context_menu.target_paths = vec![PathBuf::from("selected-a"), PathBuf::from("selected-b")];
        assert!(should_batch_rename_context_targets(&context_menu));

        context_menu.target_paths.pop();
        assert!(!should_batch_rename_context_targets(&context_menu));

        context_menu.target_paths = vec![PathBuf::from("selected-a"), PathBuf::from("selected-b")];
        context_menu.origin = ContextMenuOrigin::GlobalSearch;
        assert!(!should_batch_rename_context_targets(&context_menu));

        context_menu.origin = ContextMenuOrigin::SidebarTree;
        assert!(!should_batch_rename_context_targets(&context_menu));
    }

    #[test]
    fn context_panel_identity_survives_focus_switches() {
        assert!(context_origin_is_inactive(Some(false), true));
        assert!(!context_origin_is_inactive(Some(false), false));
        assert!(!context_origin_is_inactive(None, true));
    }

    #[test]
    fn new_panel_tab_uses_context_origin_or_focused_panel_fallback() {
        use crate::app::dual_panel::ActivePanel;

        assert_eq!(
            context_origin_panel(Some(false), ActivePanel::Left),
            ActivePanel::Right
        );
        assert_eq!(
            context_origin_panel(Some(true), ActivePanel::Right),
            ActivePanel::Left
        );
        assert_eq!(
            context_origin_panel(None, ActivePanel::Right),
            ActivePanel::Right
        );
    }
}
