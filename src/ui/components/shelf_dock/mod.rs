//! The shelf, docked below the file panels and above the status bar. The
//! status bar's shelf button shows and hides it.

mod controls;
mod header;
mod list;
mod menu;
pub(crate) mod status_button;

pub(crate) use menu::block_panel_shortcuts;

use crate::app::drag_drop_state::ItemDragOrigin;
use crate::app::shelf_state::{ShelfScope, ShelfTransferKind};
use crate::app::ImageViewerApp;
use crate::ui::theme;
use eframe::egui;
use std::path::PathBuf;

/// Share of the file area the expanded list may take before it scrolls.
const MAX_LIST_SHARE: f32 = 0.45;

pub(crate) enum ShelfAction {
    /// Shows or hides the dock, from the status bar.
    ToggleOpen,
    Remove(PathBuf),
    Clear,
    /// Takes the selected items, or all of them, off the shelf.
    RemoveTargets,
    Select {
        index: usize,
        ctrl: bool,
        shift: bool,
    },
    ClearSelection,
    Transfer(ShelfTransferKind, ShelfScope),
    /// The dragged items were released over the shelf.
    AddDragged,
    /// Items dragged from the shelf were released back over it.
    CancelDrag,
    BeginDrag {
        paths: Vec<PathBuf>,
        primary_is_dir: bool,
    },
}

/// Docks the shelf at the bottom of `ui`, the area between the side panels,
/// before the file panels take the remaining height, and applies what the
/// user did with it.
pub(crate) fn render(app: &mut ImageViewerApp, ui: &mut egui::Ui) {
    if !app.shelf.open {
        return;
    }
    // The same fill as the navigation sidebar and the details panel.
    let fill = theme::effects::surface(
        ui.ctx(),
        if ui.visuals().dark_mode {
            egui::Color32::from_gray(45)
        } else {
            egui::Color32::WHITE
        },
    );
    let max_list_height = ui.available_height() * MAX_LIST_SHARE;
    let action = egui::Panel::bottom("shelf_dock")
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::NONE.fill(fill))
        .show(ui, |ui| contents(app, ui, max_list_height))
        .inner;
    if let Some(action) = action {
        apply(app, action);
    }
}

fn contents(
    app: &mut ImageViewerApp,
    ui: &mut egui::Ui,
    max_list_height: f32,
) -> Option<ShelfAction> {
    let colors = theme::settings_colors(ui.ctx());
    let dock = ui.max_rect();
    ui.painter().hline(
        dock.x_range(),
        dock.top() + 0.5,
        egui::Stroke::new(1.0, colors.card_border),
    );
    ui.spacing_mut().item_spacing.y = 0.0;
    let dragging_in = app.is_item_dragging && app.item_drag_origin != ItemDragOrigin::Shelf;
    let pointer_over_dock = ui
        .input(|input| input.pointer.hover_pos())
        .is_some_and(|pointer| dock.contains(pointer));
    let drop_hovered = dragging_in && pointer_over_dock;

    let action = header::render(app, ui, dragging_in, drop_hovered).or(list::render(
        app,
        ui,
        dragging_in,
        max_list_height,
    ));

    // Releasing a drag that started here, over the dock, does nothing. The
    // file panels drawn after the dock would otherwise take the release as
    // a drop into their folder.
    if app.is_item_dragging
        && app.item_drag_origin == ItemDragOrigin::Shelf
        && pointer_over_dock
        && ui.input(|input| input.pointer.primary_released())
    {
        return Some(ShelfAction::CancelDrag);
    }
    if drop_hovered {
        ui.painter().rect_stroke(
            dock.shrink(1.0),
            4.0,
            egui::Stroke::new(2.0, colors.accent),
            egui::StrokeKind::Inside,
        );
        if ui.input(|input| input.pointer.primary_released()) {
            return Some(ShelfAction::AddDragged);
        }
    }
    action
}

pub(crate) fn apply(app: &mut ImageViewerApp, action: ShelfAction) {
    match action {
        ShelfAction::ToggleOpen => app.shelf.open = !app.shelf.open,
        ShelfAction::Remove(path) => app.shelf.remove(&path),
        ShelfAction::Clear => app.shelf.clear(),
        ShelfAction::RemoveTargets => app.shelf.remove_targets(),
        ShelfAction::Select { index, ctrl, shift } => app.shelf.click(index, ctrl, shift),
        ShelfAction::ClearSelection => app.shelf.clear_selection(),
        ShelfAction::Transfer(kind, scope) => app.transfer_shelf_here(kind, scope),
        ShelfAction::AddDragged => {
            let paths = std::mem::take(&mut app.drag_payload_paths);
            app.cancel_item_drag();
            app.add_paths_to_shelf(paths);
        }
        ShelfAction::CancelDrag => app.cancel_item_drag(),
        ShelfAction::BeginDrag {
            paths,
            primary_is_dir,
        } => {
            // The drag preview shows the first item's icon, as other drags do.
            let icon = paths.first().and_then(|first| {
                let is_dir = app
                    .shelf
                    .items()
                    .iter()
                    .any(|item| &item.path == first && item.is_dir);
                let ctx = app.ui_ctx.clone();
                app.item_icon_loader
                    .get_or_load_icon(&ctx, first, is_dir, false)
            });
            app.begin_shelf_drag(paths, primary_is_dir, icon);
        }
    }
    app.ui_ctx.request_repaint();
}

/// Lays `text` out on one line, cut with an ellipsis to `width`.
fn truncated(
    ui: &egui::Ui,
    text: String,
    font: egui::FontId,
    color: egui::Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

/// Paints `galley` left-aligned in `rect`, centred vertically.
fn paint_text(ui: &egui::Ui, rect: egui::Rect, galley: std::sync::Arc<egui::Galley>) {
    let pos = egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(pos, galley, egui::Color32::PLACEHOLDER);
}
