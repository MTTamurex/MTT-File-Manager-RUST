use crate::app::{dual_panel::ActivePanel, ImageViewerApp};
use crate::workers::archive_extraction_worker::ExtractAllRequest;
use crate::workers::file_operation_worker::FileOperationRequest;
use rust_i18n::t;
use std::path::Path;

impl ImageViewerApp {
    pub(crate) fn prompt_extract_all(&mut self, archive: &Path, panel: ActivePanel) {
        self.extract_all_dialog = Some(crate::ui::components::extract_all::Dialog::new(
            archive, panel,
        ));
        self.ui_ctx.request_repaint();
    }

    pub(crate) fn begin_extract_all(&mut self, request: ExtractAllRequest) {
        let open_folder = request.open_in.is_some();
        if self
            .file_operation_state
            .file_op_sender
            .send(FileOperationRequest::ExtractAll(request))
            .is_err()
        {
            self.notifications
                .warning(t!("operations.error_worker_unavailable"));
            return;
        }
        self.file_operation_state.file_ops_in_progress += 1;
        if open_folder && self.global_search.active {
            self.close_global_search();
        }
    }

    pub(super) fn finish_extract_all(
        &mut self,
        dest: &Path,
        result: Result<Option<ActivePanel>, String>,
    ) {
        match result {
            Ok(open_in) => {
                self.notifications.success(t!("extract.completed"));
                if let Some(panel) = open_in {
                    self.pending_extracted_folders
                        .push((panel, dest.to_string_lossy().into_owned()));
                }
            }
            Err(message) => self.notifications.warning(message),
        }
    }

    /// An extraction can finish during another modal or a pane swap.
    pub(crate) fn process_pending_extracted_folders(&mut self) {
        if self.pending_extracted_folders.is_empty()
            || self.in_inactive_panel_context
            || self.tab_navigation_blocked()
        {
            return;
        }
        for (panel, path) in std::mem::take(&mut self.pending_extracted_folders) {
            self.open_locations_in_new_tabs(panel, &[path], false);
        }
    }
}
