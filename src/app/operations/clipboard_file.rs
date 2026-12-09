//! Ctrl+V with text or a picture on the clipboard: a new file of it.

use crate::app::state::ImageViewerApp;
use crate::infrastructure::windows_clipboard::content;
use crate::workers::file_operation_worker::FileOperationRequest;
use std::path::{Path, PathBuf};

impl ImageViewerApp {
    /// True when a paste would create a file from text or a picture, because
    /// the clipboard has no files.
    pub(crate) fn paste_creates_file(&self) -> bool {
        !self.clipboard.has_content() && content::has_text_or_image()
    }

    /// The paste command's label: it says when a file will be created.
    pub(crate) fn paste_label(&self) -> String {
        if self.paste_creates_file() {
            rust_i18n::t!("context_menu.paste_as_file").to_string()
        } else {
            rust_i18n::t!("context_menu.paste").to_string()
        }
    }

    pub(super) fn paste_clipboard_as_file(&mut self, dest_folder: PathBuf) {
        if crate::domain::file_entry::is_path_inside_archive(&dest_folder)
            || !content::has_text_or_image()
        {
            return;
        }
        self.file_operation_state.file_ops_in_progress += 1;
        let request = FileOperationRequest::PasteClipboardAsFile { dest_folder };
        if self
            .file_operation_state
            .file_op_sender
            .send(request)
            .is_err()
        {
            self.file_operation_state.file_ops_in_progress = self
                .file_operation_state
                .file_ops_in_progress
                .saturating_sub(1);
            log::warn!("[FileOps] worker channel closed on paste as file");
        }
    }

    pub(crate) fn handle_clipboard_file_created(&mut self, path: &Path) {
        self.show_created_item(path, false);
        self.request_global_search_refresh();
    }
}
