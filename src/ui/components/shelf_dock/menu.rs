//! The dock header respects the selection; the status button takes every item.

use super::ShelfAction;
use crate::app::shelf_state::{ShelfScope, ShelfTransferKind};
use eframe::egui;
use rust_i18n::t;

pub(super) const STATUS_BUTTON_ID: &str = "status_shelf_button";
pub(super) const HEADER_ID: &str = "shelf_dock_header";

/// Shortcuts run before the shelf is drawn. Check the opening click as well
/// as the existing popup, which still owns input on the frame it closes.
pub(crate) fn block_panel_shortcuts(ctx: &egui::Context) -> bool {
    if !egui::Popup::is_any_open(ctx) && !ctx.input(|input| input.pointer.secondary_clicked()) {
        return false;
    }
    let active = [STATUS_BUTTON_ID, HEADER_ID]
        .into_iter()
        .filter_map(|id| ctx.read_response(egui::Id::new(id)))
        .any(|owner| owner.secondary_clicked() || owner.context_menu_opened());
    if active {
        // Also cover native Shift+Delete and Ctrl+V polling after dismissal.
        crate::ui::held_keys::reserve_on_dismissal(ctx);
    }
    active
}

pub(super) fn show(
    response: &egui::Response,
    count: usize,
    scope: ShelfScope,
    has_destination: impl FnOnce() -> bool,
) -> Option<ShelfAction> {
    let mut action = None;
    let menu = response.context_menu(|ui| {
        let can_transfer = count > 0 && has_destination();
        let (copy, move_here) = match scope {
            ShelfScope::SelectionOrAll => (t!("shelf.copy_here"), t!("shelf.move_here")),
            ShelfScope::All => (t!("shelf.copy_all_here"), t!("shelf.move_all_here")),
        };
        for (kind, label) in [
            (ShelfTransferKind::Copy, copy),
            (ShelfTransferKind::Move, move_here),
        ] {
            if ui
                .add_enabled(can_transfer, egui::Button::new(label))
                .clicked()
            {
                action = Some(ShelfAction::Transfer(kind, scope));
                ui.close();
            }
        }
        ui.separator();
        if ui
            .add_enabled(count > 0, egui::Button::new(t!("shelf.clear")))
            .clicked()
        {
            action = Some(ShelfAction::Clear);
            ui.close();
        }
    });
    if menu.is_some() {
        // File views also read events directly. Shift+Delete can arrive as Cut.
        response.ctx.input_mut(|input| {
            input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::Key { pressed: true, .. }
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_)
                )
            });
        });
    }
    action
}

#[cfg(test)]
mod tests;
