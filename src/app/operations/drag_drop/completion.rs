use super::validation::{should_confirm_drag_move, DragDropOperation};
use crate::app::drag_drop_state::{
    ItemDragOrigin, PendingDragMoveConfirmation, StaleItemDragCheck,
};
use crate::app::state::ImageViewerApp;
use crate::workers::file_operation_worker::FileOperationRequest;
use eframe::egui;

impl ImageViewerApp {
    /// Uses the modifiers held at release, not those held when the drag started.
    pub fn complete_item_drag(&mut self, ctrl_pressed: bool, shift_pressed: bool) {
        if self.file_panel_input_blocked_by_drag_move_confirmation() {
            self.cancel_item_drag();
            return;
        }
        if !self.is_item_dragging {
            return;
        }
        let drag_origin = self.item_drag_origin;
        let cross_panel_target = self.drag_cross_panel_target.clone().filter(|target| {
            !target
                .to_str()
                .is_some_and(crate::domain::special_paths::is_virtual_path)
        });
        let Some(dest_folder) = self.drag_target_folder.clone().or(cross_panel_target) else {
            self.cancel_item_drag();
            return;
        };
        let dest_folder = self.resolve_network_location_path(&dest_folder);
        if !self.is_valid_drop_target(&dest_folder) {
            self.cancel_item_drag();
            return;
        }
        let operation = self.resolve_drag_operation(&dest_folder, ctrl_pressed, shift_pressed);
        let Some(source_folder) = self.drag_source_folder.clone() else {
            self.cancel_item_drag();
            return;
        };
        let paths = std::mem::take(&mut self.drag_payload_paths);
        if paths.is_empty() {
            self.cancel_item_drag();
            return;
        }
        if should_confirm_drag_move(operation) {
            self.pending_drag_move_confirmation = Some(PendingDragMoveConfirmation::new(
                paths,
                dest_folder,
                Some(source_folder),
                drag_origin,
            ));
            self.cancel_item_drag();
            if drag_origin == ItemDragOrigin::GlobalSearch {
                self.global_search.suspended_for_drag = true;
            }
            self.ui_ctx.request_repaint();
            return;
        }
        let hwnd = self.shell_op_hwnd();
        let sources = paths.clone();
        let request = match operation {
            DragDropOperation::Copy => FileOperationRequest::copy_batch(paths, dest_folder, hwnd),
            DragDropOperation::Move => FileOperationRequest::move_batch(paths, dest_folder, hwnd),
            DragDropOperation::Link => FileOperationRequest::CreateShortcuts { paths, dest_folder },
        };
        if !self.dispatch_drop_request(drag_origin, operation, &sources, request) {
            self.cancel_item_drag();
            self.ui_ctx.request_repaint();
            return;
        }
        match drag_origin {
            ItemDragOrigin::GlobalSearch => {
                self.cancel_item_drag();
                self.close_global_search();
            }
            ItemDragOrigin::Shelf => self.cancel_item_drag(),
            ItemDragOrigin::FileView => {
                self.clear_selection_after_drag_file_operation(Some(&source_folder))
            }
        }
        self.ui_ctx.request_repaint();
    }

    /// Drops the dragged items into `folder` (a sidebar folder, a tab or a path
    /// segment), with the modifiers held at release.
    pub(crate) fn drop_dragged_items_into(&mut self, folder: &str) {
        if !self.is_item_dragging || self.file_panel_input_blocked_by_drag_move_confirmation() {
            return;
        }
        let target = std::path::PathBuf::from(folder);
        if !self.is_valid_drop_target(&target) {
            self.cancel_item_drag();
            return;
        }
        self.drag_target_folder = Some(target);
        let (ctrl, shift) = self.ui_ctx.input(|input| {
            (
                input.modifiers.ctrl || input.modifiers.command,
                input.modifiers.shift,
            )
        });
        self.complete_item_drag(ctrl, shift);
    }

    /// Cancels a drag whose primary-button release went to another window.
    pub(crate) fn cancel_stale_item_drag(&mut self, ctx: &egui::Context) {
        let dragging =
            self.is_item_dragging && !self.file_panel_input_blocked_by_drag_move_confirmation();
        let (primary_pressed, primary_released) = ctx.input(|input| {
            (
                input.pointer.primary_pressed(),
                input.pointer.primary_released(),
            )
        });
        let os_primary_down =
            dragging && crate::infrastructure::windows::key_state::is_primary_mouse_button_down();
        match self.stale_item_drag_monitor.update(
            dragging,
            primary_pressed,
            primary_released,
            os_primary_down,
        ) {
            StaleItemDragCheck::Keep => {}
            StaleItemDragCheck::Recheck => ctx.request_repaint(),
            StaleItemDragCheck::Cancel => {
                log::warn!("[DRAG] Cancelling item drag whose button release was lost");
                self.cancel_item_drag();
                // egui still reports the button down, so the file view would
                // restart the drag on the next pass until a fresh press arrives.
                self.arm_outbound_drag_input_guard();
                ctx.request_repaint();
            }
        }
    }
}
