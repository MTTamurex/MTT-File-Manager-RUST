//! Cloud drives, drives and network locations of the compact sidebar.

use super::cell::{floating_editor, Cell};
use crate::application::sidebar_tree::SidebarFolderTarget;
use crate::domain::icon_area::IconArea;
use crate::infrastructure::windows::DriveType;
use crate::ui::sidebar::{get_cached_drive_type, SidebarAction, SidebarContext};
use eframe::egui::{self, Rect};
use std::path::Path;

const USAGE_BAR_WIDTH: f32 = 24.0;
const USAGE_BAR_HEIGHT: f32 = 3.0;
/// The icon moves up to leave room for the usage bar under it.
const ICON_LIFT: f32 = 3.0;

pub(super) fn cloud_roots(
    ui: &mut egui::Ui,
    ctx: &mut SidebarContext,
    action: &mut Option<SidebarAction>,
) {
    for root in ctx.cloud_roots {
        let root_path = Path::new(&root.path);
        let name = root_path
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_else(|| root.label.as_str().into());
        // Same id as the full row, so its menu and rename find this item.
        let target = SidebarFolderTarget::new(
            egui::Id::new("cloud_tree").with(&root.path),
            root_path,
            &name,
        );
        let navigation_selected = !ctx.is_computer_view
            && !ctx.is_recycle_bin_view
            && crate::ui::sidebar_cloud_roots::path_starts_with_case_insensitive(
                ctx.current_path,
                &root.path,
            );
        let selected = crate::ui::sidebar_selection::row_is_selected(
            ctx.context_selection,
            root_path,
            Some(target.node_id),
            navigation_selected,
        );
        let cell = Cell::new(ui, ctx, selected, true);
        if let Some(icon) = ctx.icon_loader.get_or_load_cloud_root_icon(
            ui.ctx(),
            IconArea::ListPlaces,
            &root.path,
            root.icon_resource.as_deref(),
        ) {
            cell.paint_texture(ui, &icon, cell.icon_rect(0.0));
        }
        cell.tooltip(&root.label);
        folder_gestures(ui, ctx, action, &cell, &root.path, target);
    }
}

/// Local drives first, then network drives, as in the full sidebar.
pub(super) fn drives(
    ui: &mut egui::Ui,
    ctx: &mut SidebarContext,
    action: &mut Option<SidebarAction>,
) {
    let (network, local): (Vec<_>, Vec<_>) = ctx
        .disks
        .iter()
        .partition(|(path, _)| get_cached_drive_type(path) == DriveType::Remote);
    for (disk_path, disk_label) in local.into_iter().chain(network) {
        drive(ui, ctx, action, disk_path, disk_label);
    }
}

fn drive(
    ui: &mut egui::Ui,
    ctx: &mut SidebarContext,
    action: &mut Option<SidebarAction>,
    disk_path: &str,
    disk_label: &str,
) {
    let drive_info = ctx.drive_info_cache.get(disk_path).or_else(|| {
        crate::app::drive_state::normalize_drive_root_key(disk_path)
            .and_then(|root| ctx.drive_info_cache.get(&root))
    });
    let navigation_selected = !ctx.is_computer_view && ctx.current_path.starts_with(disk_path);
    let selected = crate::ui::sidebar_selection::row_is_selected(
        ctx.context_selection,
        Path::new(disk_path),
        None,
        navigation_selected,
    );
    let cell = Cell::new(ui, ctx, selected, true);

    if ui.is_rect_visible(cell.rect) {
        let icon_rect = cell.icon_rect(ICON_LIFT);
        if let Some(icon) =
            ctx.icon_loader
                .get_or_load_drive_icon(ui.ctx(), IconArea::ListPlaces, disk_path)
        {
            cell.paint_texture(ui, &icon, icon_rect);
        }
        if let Some(info) = drive_info {
            crate::ui::drive_health_badge::paint_health_badge(ui.painter(), icon_rect, info);
            if let Some(ratio) =
                crate::ui::theme::drive_usage_ratio(info.total_space, info.free_space)
            {
                paint_usage_bar(ui, icon_rect, ratio);
            }
        }
    }

    if ctx.drive_info_cache.contains_key(disk_path) {
        crate::ui::sidebar::drive_tooltip::show(ui, &cell.response, ctx, disk_path, disk_label);
    } else {
        cell.tooltip(disk_label);
    }

    if ctx
        .sidebar_renaming
        .is_some_and(|(renaming, _)| renaming == disk_path)
    {
        let rename = floating_editor(
            ui,
            cell.rect,
            egui::Id::new(("compact_drive_rename", disk_path)),
            |ui, rect| crate::ui::sidebar::drive_rename::render(ui, rect, disk_path, ctx),
        );
        if rename.is_some() {
            *action = rename;
        }
    } else if cell.dropped(ui, ctx) {
        *action = Some(SidebarAction::DropItemsTo(disk_path.to_string()));
    } else if cell.clicked() {
        crate::infrastructure::diagnostic_logger::navigation_trace::begin_sidebar_drive();
        *action = Some(SidebarAction::NavigateTo(disk_path.to_string()));
    } else if cell.middle_clicked() {
        *action = Some(SidebarAction::OpenInNewTab(disk_path.to_string()));
    } else if cell.secondary_clicked() {
        *action = Some(SidebarAction::OpenDriveContextMenu(disk_path.to_string()));
    }
}

fn paint_usage_bar(ui: &egui::Ui, icon_rect: Rect, ratio: f32) {
    let bar = Rect::from_center_size(
        egui::pos2(
            icon_rect.center().x,
            icon_rect.bottom() + 3.0 + USAGE_BAR_HEIGHT / 2.0,
        ),
        egui::vec2(USAGE_BAR_WIDTH, USAGE_BAR_HEIGHT),
    );
    let painter = ui.painter();
    painter.rect_filled(
        bar,
        1.0,
        crate::ui::theme::drive_usage_background_color(ui.ctx()),
    );
    let filled = bar.width() * ratio.clamp(0.0, 1.0);
    if filled > 0.0 {
        painter.rect_filled(
            Rect::from_min_size(bar.min, egui::vec2(filled, bar.height())),
            1.0,
            crate::ui::theme::drive_usage_color(ui.ctx(), ratio),
        );
    }
}

pub(super) fn network_locations(
    ui: &mut egui::Ui,
    ctx: &mut SidebarContext,
    action: &mut Option<SidebarAction>,
) {
    for location in ctx.network_locations {
        let target = SidebarFolderTarget::new(
            egui::Id::new("compact_network_locations").with(&location.shortcut_path),
            Path::new(&location.shortcut_path),
            &location.label,
        );
        let navigation_selected = !ctx.is_computer_view
            && !ctx.is_recycle_bin_view
            && crate::ui::sidebar_network_locations::path_is_at_or_under(
                ctx.current_path,
                &location.path,
            );
        let selected = crate::ui::sidebar_selection::row_is_selected(
            ctx.context_selection,
            &target.path,
            Some(target.node_id),
            navigation_selected,
        );
        let cell = Cell::new(ui, ctx, selected, true);
        let icon = ctx
            .icon_loader
            .get_or_load_network_location_icon(ui.ctx(), IconArea::ListPlaces)
            .or_else(|| ctx.icon_loader.native_folder_icon().cloned());
        if let Some(icon) = icon {
            cell.paint_texture(ui, &icon, cell.icon_rect(0.0));
        }
        cell.tooltip(&location.label);
        folder_gestures(ui, ctx, action, &cell, &location.path, target);
    }
}

/// Cloud drives and network locations: navigate, open in a new tab, open the
/// folder menu, take dropped items, and rename beside the cell.
fn folder_gestures(
    ui: &mut egui::Ui,
    ctx: &mut SidebarContext,
    action: &mut Option<SidebarAction>,
    cell: &Cell,
    path: &str,
    target: SidebarFolderTarget,
) {
    if let Some(editing) = ctx.folder_rename.filter(|editing| editing.matches(&target)) {
        let rename = floating_editor(ui, cell.rect, target.node_id.with("compact"), |ui, rect| {
            crate::ui::sidebar_tree::rename::render(ui, rect, editing)
        });
        if let Some(rename) = rename {
            *action = Some(rename.into());
        }
    } else if cell.dropped(ui, ctx) {
        *action = Some(SidebarAction::DropItemsTo(path.to_string()));
    } else if cell.clicked() {
        *action = Some(SidebarAction::NavigateTo(path.to_string()));
    } else if cell.middle_clicked() {
        *action = Some(SidebarAction::OpenInNewTab(path.to_string()));
    } else if cell.secondary_clicked() {
        *action = Some(SidebarAction::OpenTreeContextMenu(target));
    }
}
