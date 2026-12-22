//! Drags that start outside the file view, from a list of paths: global
//! search results and the shelf.

use super::validation::DragDropOperation;
use crate::app::drag_drop_state::{ItemDragOrigin, OutboundDragInputGuard};
use crate::app::shelf_state::ShelfTransferKind;
use crate::app::state::ImageViewerApp;
use crate::workers::file_operation_worker::FileOperationRequest;
use std::path::{Path, PathBuf};

impl ImageViewerApp {
    pub(crate) fn begin_global_search_drag(
        &mut self,
        paths: Vec<PathBuf>,
        primary_is_directory: bool,
        icon: Option<eframe::egui::TextureHandle>,
    ) {
        if self.begin_list_drag(
            ItemDragOrigin::GlobalSearch,
            paths,
            primary_is_directory,
            icon,
        ) {
            self.global_search.suspended_for_drag = true;
            self.global_search.rename_state = None;
        }
    }

    pub(crate) fn begin_shelf_drag(
        &mut self,
        paths: Vec<PathBuf>,
        primary_is_directory: bool,
        icon: Option<eframe::egui::TextureHandle>,
    ) {
        self.begin_list_drag(ItemDragOrigin::Shelf, paths, primary_is_directory, icon);
    }

    /// Starts a drag of `paths`. Returns false when no drag could start.
    fn begin_list_drag(
        &mut self,
        origin: ItemDragOrigin,
        paths: Vec<PathBuf>,
        primary_is_directory: bool,
        icon: Option<eframe::egui::TextureHandle>,
    ) -> bool {
        if paths.is_empty()
            || self.is_item_dragging
            || self.outbound_drag_input_guard != OutboundDragInputGuard::Inactive
            || self.file_panel_input_blocked_by_drag_move_confirmation()
            || !self
                .ui_ctx
                .input(|i| i.pointer.button_down(eframe::egui::PointerButton::Primary))
        {
            return false;
        }

        self.is_item_dragging = true;
        self.item_drag_origin = origin;
        self.drag_payload_is_single_directory = paths.len() == 1 && primary_is_directory;
        self.drag_source_folder = paths
            .first()
            .and_then(|path| path.parent().map(Path::to_path_buf));
        self.drag_payload_paths = paths;
        self.drag_target_folder = None;
        self.drag_hovered_folder = None;
        self.drag_cross_panel_target = None;
        self.drag_source_cross_panel_context = false;
        self.drag_icon_cache = icon;
        self.context_menu.close();
        self.ui_ctx.request_repaint();
        true
    }

    /// Sends a drop's request. A copy or move dragged from the shelf reports
    /// its result back, so the shelf keeps only what was not transferred.
    pub(super) fn dispatch_drop_request(
        &mut self,
        origin: ItemDragOrigin,
        operation: DragDropOperation,
        sources: &[PathBuf],
        request: FileOperationRequest,
    ) -> bool {
        let kind = match operation {
            DragDropOperation::Copy => Some(ShelfTransferKind::Copy),
            DragDropOperation::Move => Some(ShelfTransferKind::Move),
            DragDropOperation::Link => None,
        };
        let shelf_transfer = kind
            .filter(|_| origin == ItemDragOrigin::Shelf)
            .and_then(|kind| self.shelf.begin_transfer_of(kind, sources.to_vec()));
        match shelf_transfer {
            Some((token, _)) => self.send_shelf_request(token, request),
            None => self.dispatch_drag_file_operation(request),
        }
    }
}
