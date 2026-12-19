use super::{sanitize_destination_folder, FileOperationResult};
use crate::application::clipboard_file;
use crate::infrastructure::windows_clipboard::content;
use std::path::PathBuf;
use std::sync::mpsc::Sender;

/// Reads the clipboard here, not on the UI thread: the program that copied may
/// render its data only when asked, and a picture is converted to PNG.
pub(super) fn paste(dest_folder: PathBuf, sender: &Sender<FileOperationResult>) {
    let result = sanitize_destination_folder(&dest_folder).and_then(|folder| {
        let pasted = content::read()?
            .ok_or_else(|| rust_i18n::t!("operations.paste_nothing").to_string())?;
        clipboard_file::create(&folder, pasted, &clipboard_file::local_stamp())
    });
    let _ = sender.send(match result {
        Ok(path) => FileOperationResult::ClipboardFileCreated { path },
        Err(message) => FileOperationResult::OperationFailed { message },
    });
}
