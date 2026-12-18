//! Compact sidebar: a narrow strip with one icon per place, drive and tag,
//! and the name in a tooltip. Section titles, collapse arrows and folder
//! trees belong to the full sidebar only.

mod cell;
mod drives;
mod places;
mod tags;
#[cfg(test)]
mod tests;

use super::{SidebarAction, SidebarContext};
use eframe::egui;

/// Width of the compact sidebar: its icons share the full sidebar's column.
pub(crate) const COMPACT_WIDTH: f32 = super::ICON_CENTER_X * 2.0;
pub(crate) use cell::ICON_SIZE as COMPACT_ICON_SIZE;
const GROUP_GAP: f32 = 6.0;

pub(crate) fn render(
    ui: &mut egui::Ui,
    ctx: &mut SidebarContext,
    quick_access_visible: bool,
) -> Option<SidebarAction> {
    let mut action = None;
    egui::ScrollArea::vertical()
        .id_salt("sidebar_compact_scroll")
        .auto_shrink([false, false])
        // The strip is too narrow for a bar: the wheel scrolls it.
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add_space(10.0);
            places::this_pc(ui, ctx, &mut action);

            let has_quick_access = quick_access_visible
                && (ctx.show_recycle_bin
                    || !ctx.pinned_folders.is_empty()
                    || !ctx.folder_groups.is_empty());
            if has_quick_access {
                divider(ui);
                if ctx.show_recycle_bin {
                    places::recycle_bin(ui, ctx, &mut action);
                }
                places::quick_access_items(ui, ctx, &mut action);
            }
            if !ctx.cloud_roots.is_empty() {
                divider(ui);
                drives::cloud_roots(ui, ctx, &mut action);
            }
            if !ctx.disks.is_empty() {
                divider(ui);
                drives::drives(ui, ctx, &mut action);
            }
            if !ctx.network_locations.is_empty() {
                divider(ui);
                drives::network_locations(ui, ctx, &mut action);
            }
            if ctx.show_tags && !ctx.sidebar_tag_ids.is_empty() {
                divider(ui);
                tags::render(ui, ctx, &mut action);
            }
            ui.add_space(GROUP_GAP);
        });
    action
}

/// Thin rule between groups, in place of the section titles.
fn divider(ui: &mut egui::Ui) {
    ui.add_space(GROUP_GAP);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    let line = rect.shrink2(egui::vec2(10.0, 0.0));
    ui.painter().hline(
        line.x_range(),
        line.center().y,
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    ui.add_space(GROUP_GAP);
}
