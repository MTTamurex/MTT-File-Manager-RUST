//! Top-level tags of the compact sidebar, each in its own colour.

use super::cell::{Cell, ICON_SIZE};
use crate::ui::sidebar::{SidebarAction, SidebarContext};
use eframe::egui;

pub(super) fn render(
    ui: &mut egui::Ui,
    ctx: &mut SidebarContext,
    action: &mut Option<SidebarAction>,
) {
    let (roots, children) =
        crate::ui::sidebar::tags::build_sidebar_tag_tree(ctx.sidebar_tag_ids, ctx.tag_definitions);
    for tag_id in roots {
        let Some(tag) = ctx.tag_definitions.get(&tag_id) else {
            continue;
        };
        let selected = ctx.active_tag_filter == Some(tag.id);
        let cell = Cell::new(ui, ctx, selected, false);
        if ui.is_rect_visible(cell.rect) {
            crate::ui::tag_icon::paint_filled(
                ui.painter(),
                cell.rect.center(),
                ICON_SIZE * 0.9,
                tag.color.to_color32(),
            );
        }
        let has_children = children.get(&tag.id).is_some_and(|ids| !ids.is_empty());
        let count = if has_children {
            ctx.subtree_tag_counts.get(&tag.id)
        } else {
            ctx.tag_counts.get(&tag.id)
        }
        .copied()
        .unwrap_or(0);
        cell.tooltip(&format!("{} ({count})", tag.name));
        if cell.clicked() {
            *action = Some(SidebarAction::FilterByTag((!selected).then_some(tag.id)));
        } else if cell.middle_clicked() {
            *action = Some(SidebarAction::OpenInNewTab(
                crate::domain::special_paths::tag_view_path(tag.id),
            ));
        }
    }
}
