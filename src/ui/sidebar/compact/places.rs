//! This PC, the Recycle Bin and the Quick Access items of the compact sidebar.

use super::cell::{Cell, ICON_SIZE};
use crate::domain::quick_access_item::{ordered_quick_access_items, QuickAccessItem};
use crate::domain::special_paths::{COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID};
use crate::ui::sidebar::{SidebarAction, SidebarContext};
use eframe::egui::{self, Color32};
use rust_i18n::t;

pub(super) fn this_pc(
    ui: &mut egui::Ui,
    ctx: &mut SidebarContext,
    action: &mut Option<SidebarAction>,
) {
    let cell = Cell::new(ui, ctx, ctx.is_computer_view, false);
    let icon = crate::ui::icon_pack::id_texture(
        ui.ctx(),
        crate::domain::icon_area::IconArea::ListPlaces,
        crate::ui::icon_pack::IconId::Computer,
        crate::domain::file_entry::IconSize::Large,
    )
    .or_else(|| ctx.computer_icon.cloned());
    if let Some(icon) = &icon {
        cell.paint_texture(ui, icon, cell.icon_rect(0.0));
    }
    cell.tooltip(&t!("nav.computer"));
    if cell.clicked() {
        *action = Some(SidebarAction::NavigateToComputer);
    } else if cell.middle_clicked() {
        *action = Some(SidebarAction::OpenInNewTab(COMPUTER_VIEW_ID.to_string()));
    } else if cell.secondary_clicked() {
        *action = Some(SidebarAction::OpenComputerContextMenu);
    }
}

pub(super) fn recycle_bin(
    ui: &mut egui::Ui,
    ctx: &mut SidebarContext,
    action: &mut Option<SidebarAction>,
) {
    let cell = Cell::new(
        ui,
        ctx,
        ctx.is_recycle_bin_view,
        ctx.can_drop_items_to_recycle_bin,
    );
    if let Some(icon) = ctx
        .icon_loader
        .ensure_recycle_bin_icon(ui.ctx(), crate::domain::icon_area::IconArea::ListPlaces)
    {
        cell.paint_texture(ui, &icon, cell.icon_rect(0.0));
    }
    cell.tooltip(&t!("nav.recycle_bin"));
    if ctx.can_drop_items_to_recycle_bin && cell.dropped(ui, ctx) {
        *action = Some(SidebarAction::DropItemsToRecycleBin);
    } else if cell.clicked() {
        *action = Some(SidebarAction::NavigateToRecycleBin);
    } else if cell.middle_clicked() {
        *action = Some(SidebarAction::OpenInNewTab(RECYCLE_BIN_VIEW_ID.to_string()));
    }
}

/// Pinned folders and folder groups, in their Quick Access order.
pub(super) fn quick_access_items(
    ui: &mut egui::Ui,
    ctx: &mut SidebarContext,
    action: &mut Option<SidebarAction>,
) {
    for item in ordered_quick_access_items(ctx.pinned_folders, ctx.folder_groups) {
        match item {
            QuickAccessItem::PinnedFolder(path) => pinned_folder(ui, ctx, action, &path),
            QuickAccessItem::FolderGroup(group_id) => folder_group(ui, ctx, action, group_id),
        }
    }
}

fn pinned_folder(
    ui: &mut egui::Ui,
    ctx: &mut SidebarContext,
    action: &mut Option<SidebarAction>,
    path: &str,
) {
    let Some(pinned) = ctx.pinned_folders.iter().find(|pinned| pinned.path == path) else {
        return;
    };
    let selected =
        !ctx.is_computer_view && !ctx.is_recycle_bin_view && ctx.current_path == pinned.path;
    let cell = Cell::new(ui, ctx, selected, true);
    if let Some(icon) = ctx.icon_loader.get_or_load_folder_navigation_icon(
        ui.ctx(),
        crate::domain::icon_area::IconArea::Folders,
        &pinned.path,
    ) {
        cell.paint_texture(ui, &icon, cell.icon_rect(0.0));
    }
    let name = crate::infrastructure::onedrive::special_folder_display_name(std::path::Path::new(
        &pinned.path,
    ))
    .unwrap_or_else(|| pinned.display_name.clone());
    cell.tooltip(&name);

    let pointer = ui.input(|input| input.pointer.hover_pos());
    let drops_into = pointer.is_some_and(|pointer| {
        crate::ui::sidebar::item_drop::drops_into(cell.rect, pointer, ctx.is_folder_dragging)
    });
    if drops_into && cell.dropped(ui, ctx) {
        *action = Some(SidebarAction::DropItemsTo(pinned.path.clone()));
    } else if cell.clicked() {
        *action = Some(SidebarAction::NavigateTo(pinned.path.clone()));
    } else if cell.middle_clicked() {
        *action = Some(SidebarAction::OpenInNewTab(pinned.path.clone()));
    }
    // The full row unpins with its pin button; here the menu does it.
    let enabled = !ctx.is_renaming && !ctx.is_item_dragging;
    cell.response.context_menu(|ui| {
        if ui
            .add_enabled(
                enabled,
                egui::Button::new(t!("sidebar.remove_from_quick_access")),
            )
            .clicked()
        {
            *action = Some(SidebarAction::UnpinFolder(pinned.path.clone()));
            ui.close();
        }
    });
}

fn folder_group(
    ui: &mut egui::Ui,
    ctx: &mut SidebarContext,
    action: &mut Option<SidebarAction>,
    group_id: i64,
) {
    let Some(group) = ctx.folder_groups.iter().find(|group| group.id == group_id) else {
        return;
    };
    let cell = Cell::new(ui, ctx, false, false);
    if ui.is_rect_visible(cell.rect)
        && !crate::ui::icon_pack::paint_glyph(
            ui.painter(),
            crate::ui::icon_pack::IconId::Group,
            cell.rect.center(),
            ICON_SIZE * 0.85,
            Color32::from_gray(130),
        )
    {
        ui.painter().text(
            cell.rect.center(),
            egui::Align2::CENTER_CENTER,
            "▤",
            egui::FontId::proportional(ICON_SIZE * 0.85),
            Color32::from_gray(130),
        );
    }
    let response = cell.response.clone().on_hover_ui(|ui| {
        crate::ui::folder_group_tooltip::render(ui, group, ctx.tag_definitions);
    });
    if cell.clicked() {
        *action = Some(SidebarAction::OpenFolderGroup(group.id));
    }
    crate::ui::sidebar::folder_groups::context_menu(&response, ctx, action, group);
}
