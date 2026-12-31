use crate::app::sidebar_mode::SidebarMode;
use crate::app::ImageViewerApp;
use crate::ui::sidebar::{SidebarAction, SidebarContext};
use crate::ui::theme;
use eframe::egui;

use super::sidebar_layout;

mod independent;
mod quick_access;
mod unified;

pub(super) fn frame(ui: &egui::Ui, overlay: bool) -> egui::Frame {
    let legacy = if ui.visuals().dark_mode {
        theme::COLOR_DARK_BG
    } else {
        egui::Color32::WHITE
    };
    let fill = theme::palette::surface(ui.ctx(), legacy);
    egui::Frame::NONE.fill(if overlay {
        theme::effects::overlay(ui.ctx(), fill)
    } else {
        theme::effects::bar(ui.ctx(), fill)
    })
}

/// `overlay`: where the auto-hidden sidebar opens over the content, when it is
/// not pinned.
pub(super) fn render(
    app: &mut ImageViewerApp,
    root_ui: &mut egui::Ui,
    overlay: Option<egui::Rect>,
    target_width: f32,
) -> Option<SidebarAction> {
    let started = std::time::Instant::now();
    let mode = app.explorer_preferences.sidebar_mode;
    if mode == SidebarMode::AutoHide && overlay.is_none() {
        app.cancel_sidebar_edits();
        return None;
    }
    let ctx = root_ui.ctx().clone();
    crate::ui::sidebar_tree::rename::begin_frame(&ctx);
    let can_drop_items_to_recycle_bin = app.can_drop_drag_payload_to_recycle_bin();
    let frame = frame(root_ui, overlay.is_some());
    let contents = |ui: &mut egui::Ui| {
        // Register before rows so item context menus retain priority.
        let background = ui.interact(
            ui.max_rect(),
            ui.id().with("sidebar_background_menu"),
            egui::Sense::click(),
        );
        let action = if app.explorer_preferences.sidebar_unified_scroll {
            unified::render(app, ui, can_drop_items_to_recycle_bin)
        } else {
            independent::render(app, ui, can_drop_items_to_recycle_bin)
        };
        action.or(crate::ui::sidebar::section_menu::menu(
            &background,
            app.is_item_dragging
                || app.renaming_state.is_some()
                || app.sidebar_renaming.is_some()
                || app.sidebar_folder_rename.is_some(),
        ))
    };
    let inner = match overlay {
        _ if mode == SidebarMode::Compact => {
            let quick_access_visible = app.show_quick_access
                && app.quick_access_placement
                    == crate::app::navigation_state::QuickAccessPlacement::Sidebar;
            egui::Panel::left("sidebar_compact")
                .exact_size(crate::ui::sidebar::COMPACT_WIDTH)
                .resizable(false)
                .frame(frame)
                .show(root_ui, |ui| {
                    let mut sidebar_ctx = context(app, can_drop_items_to_recycle_bin);
                    crate::ui::sidebar::compact::render(ui, &mut sidebar_ctx, quick_access_visible)
                })
                .inner
        }
        Some(rect) => super::autohide::show_overlay(
            root_ui,
            "sidebar_overlay",
            super::autohide::OverlaySide::Left,
            rect,
            frame,
            contents,
        ),
        None => {
            egui::Panel::left("sidebar")
                .exact_size(target_width)
                .resizable(false)
                .frame(frame)
                .show(root_ui, contents)
                .inner
        }
    };

    app.sidebar_rename_focus = false;
    crate::ui::sidebar_tree::rename::finish_frame(&ctx, &mut app.sidebar_folder_rename);
    let action = match inner {
        Some(SidebarAction::OpenComputerContextMenu) => {
            app.open_sidebar_context_menu(
                &ctx,
                crate::domain::special_paths::COMPUTER_VIEW_ID.to_string(),
            );
            None
        }
        Some(SidebarAction::OpenDriveContextMenu(path)) => {
            app.open_sidebar_context_menu(&ctx, path);
            None
        }
        Some(SidebarAction::OpenTreeContextMenu(target)) => {
            app.open_sidebar_folder_context_menu(&ctx, target);
            None
        }
        other => other,
    };
    let elapsed = started.elapsed().as_millis();
    if elapsed > 50 {
        log::warn!(
            "[PERF-SIDEBAR-PANEL] show={}ms (egui panel + scroll + content)",
            elapsed
        );
    }
    action
}

fn context(app: &mut ImageViewerApp, can_drop_items_to_recycle_bin: bool) -> SidebarContext<'_> {
    let is_folder_dragging = app.is_item_dragging && app.drag_payload_is_single_directory;
    SidebarContext {
        disks: &app.drive_state.disks,
        drive_info_cache: &app.drive_state.drive_info_cache,
        cloud_roots: &app.drive_state.cloud_roots,
        network_locations: &app.drive_state.network_locations,
        current_path: &app.navigation_state.current_path,
        context_selection: crate::ui::sidebar_selection::SidebarContextSelection::from_menu(
            &app.context_menu,
        ),
        is_computer_view: app.navigation_state.is_computer_view,
        is_recycle_bin_view: app.navigation_state.is_recycle_bin_view,
        computer_icon: app.cache_manager.computer_icon.as_ref(),
        is_renaming: app.renaming_state.is_some()
            || app.sidebar_renaming.is_some()
            || app.sidebar_folder_rename.is_some(),
        icon_loader: &mut app.item_icon_loader,
        pinned_folders: &app.pinned_folders,
        folder_groups: &app.folder_groups,
        is_item_dragging: app.is_item_dragging,
        can_drop_items_to_recycle_bin,
        is_folder_dragging,
        dragging_path: if is_folder_dragging {
            app.drag_payload_paths
                .first()
                .and_then(|path| path.to_str())
        } else {
            None
        },
        show_recycle_bin: app.show_recycle_bin,
        show_quick_access: app.show_quick_access,
        show_tags: app.show_tags,
        collapse_quick_access: app.collapse_quick_access,
        collapse_cloud_drives: app.collapse_cloud_drives,
        collapse_local_disks: app.collapse_local_disks,
        collapse_network_drives: app.collapse_network_drives,
        collapse_network_locations: app.collapse_network_locations,
        sidebar_renaming: app
            .sidebar_renaming
            .as_ref()
            .map(|(path, text)| (path.as_str(), text.as_str())),
        sidebar_rename_focus: app.sidebar_rename_focus,
        folder_rename: app.sidebar_folder_rename.as_ref(),
        mounted_iso_drives: &app.file_operation_state.mounted_iso_drives,
        tree_state: &app.sidebar_tree,
        tag_definitions: &app.tag_definitions,
        sidebar_tag_ids: &app.sidebar_tag_ids,
        tag_counts: &app.tag_counts,
        subtree_tag_counts: &app.subtree_tag_counts,
        sidebar_tags_collapsed: &app.sidebar_tags_collapsed,
        active_tag_filter: app.active_tag_filter,
        collapse_tags: app.collapse_tags,
    }
}
