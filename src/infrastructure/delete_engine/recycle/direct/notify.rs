//! Shell change notifications Shell itself would have raised, so Explorer
//! windows and the Recycle Bin view refresh without a manual reload.

use super::volume::wide;
use std::path::Path;
use windows::core::{s, w};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Shell::{
    SHChangeNotify, SHCNE_DELETE, SHCNE_RMDIR, SHCNE_UPDATEDIR, SHCNF_FLUSHNOWAIT, SHCNF_PATHW,
};

/// Queued only; the bin update at the end of the operation flushes the queue.
pub(super) fn item_removed(original_path: &Path, is_dir: bool) {
    let event = if is_dir { SHCNE_RMDIR } else { SHCNE_DELETE };
    let path = wide(original_path);
    unsafe { SHChangeNotify(event, SHCNF_PATHW, Some(path.as_ptr().cast()), None) };
}

pub(crate) fn bin_changed(bin_dir: &Path) {
    let path = wide(bin_dir);
    unsafe {
        SHChangeNotify(
            SHCNE_UPDATEDIR,
            SHCNF_PATHW | SHCNF_FLUSHNOWAIT,
            Some(path.as_ptr().cast()),
            None,
        )
    };
}

/// Switches the desktop Recycle Bin icon between empty and full. Our
/// bindings lack this shell32 function, so it is looked up at run time; if
/// the lookup fails, only the icon is left out of date.
pub(crate) fn bin_icon_changed() {
    unsafe {
        let Ok(shell32) = GetModuleHandleW(w!("shell32.dll")) else {
            return;
        };
        let Some(entry) = GetProcAddress(shell32, s!("SHUpdateRecycleBinIcon")) else {
            return;
        };
        let update: unsafe extern "system" fn() =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, _>(entry);
        update();
    }
}
