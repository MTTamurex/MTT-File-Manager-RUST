use std::collections::HashSet;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;

use super::shfile_ops::{
    copy_item_with_shell, copy_items_with_shell, copy_operation_flags, move_item_with_shell,
    move_items_with_shell,
};
use super::transfer_tracking::{perform_tracked, perform_with_occupancy, ShellTransferOutcome};

#[cfg(test)]
#[path = "copy_tests.rs"]
mod copy_tests;
#[cfg(test)]
#[path = "move_tests.rs"]
mod move_tests;

/// RAII guard for balanced COM initialization in file operations.
/// Previously, each function called CoInitializeEx without CoUninitialize,
/// leaking COM refcounts and kernel resources on every copy/move operation.
struct FileOpComGuard(bool);
impl FileOpComGuard {
    fn init() -> Self {
        let ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
        Self(ok)
    }
}
impl Drop for FileOpComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Robust copy using IFileOperation (supports virtual paths like ZIP items).
pub fn copy_item_with_file_op(path: &Path, dest_folder: &Path, hwnd: HWND) -> ShellTransferOutcome {
    copy_item_with_occupancy(path, dest_folder, hwnd, None)
}

pub(crate) fn copy_item_with_occupancy(
    path: &Path,
    dest_folder: &Path,
    hwnd: HWND,
    occupied: Option<&mut HashSet<String>>,
) -> ShellTransferOutcome {
    let _com = FileOpComGuard::init();
    unsafe {
        // Use IFileOperation for modern Shell features (like ZIP extraction).
        let file_op: IFileOperation = match CoCreateInstance(&FileOperation, None, CLSCTX_ALL) {
            Ok(op) => op,
            Err(_) => {
                return ShellTransferOutcome::untracked(copy_item_with_shell(
                    path,
                    dest_folder,
                    hwnd,
                ))
            }
        };

        let _ = file_op.SetOwnerWindow(hwnd);
        let _ = file_op.SetOperationFlags(
            copy_operation_flags(&[path.to_path_buf()], dest_folder) | FOF_WANTNUKEWARNING,
        );

        let src_wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let src_item: IShellItem =
            match SHCreateItemFromParsingName(PCWSTR(src_wide.as_ptr()), None) {
                Ok(i) => i,
                Err(_) => {
                    return ShellTransferOutcome::untracked(copy_item_with_shell(
                        path,
                        dest_folder,
                        hwnd,
                    ))
                }
            };

        let dest_wide: Vec<u16> = dest_folder
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dest_item: IShellItem =
            match SHCreateItemFromParsingName(PCWSTR(dest_wide.as_ptr()), None) {
                Ok(i) => i,
                Err(_) => {
                    return ShellTransferOutcome::untracked(copy_item_with_shell(
                        path,
                        dest_folder,
                        hwnd,
                    ))
                }
            };

        if file_op.CopyItem(&src_item, &dest_item, None, None).is_err() {
            return ShellTransferOutcome::untracked(copy_item_with_shell(path, dest_folder, hwnd));
        }

        perform_with_occupancy(
            &file_op,
            std::slice::from_ref(&path.to_path_buf()),
            occupied,
        )
    }
}

/// Robust copy of multiple items using IFileOperation (supports virtual paths like ZIP items).
/// This produces a single progress dialog for all files.
pub fn copy_items_with_file_op(
    paths: &[PathBuf],
    dest_folder: &Path,
    hwnd: HWND,
) -> ShellTransferOutcome {
    copy_items_with_occupancy(paths, dest_folder, hwnd, None)
}

pub(crate) fn copy_items_with_occupancy(
    paths: &[PathBuf],
    dest_folder: &Path,
    hwnd: HWND,
    occupied: Option<&mut HashSet<String>>,
) -> ShellTransferOutcome {
    if paths.is_empty() {
        return ShellTransferOutcome::untracked(false);
    }

    let _com = FileOpComGuard::init();
    unsafe {
        // Use IFileOperation for modern Shell features (like ZIP extraction).
        let file_op: IFileOperation = match CoCreateInstance(&FileOperation, None, CLSCTX_ALL) {
            Ok(op) => op,
            Err(_) => {
                return ShellTransferOutcome::untracked(copy_items_with_shell(
                    paths,
                    dest_folder,
                    hwnd,
                ))
            }
        };

        let _ = file_op.SetOwnerWindow(hwnd);
        let _ = file_op
            .SetOperationFlags(copy_operation_flags(paths, dest_folder) | FOF_WANTNUKEWARNING);

        // Get destination as IShellItem.
        let dest_wide: Vec<u16> = dest_folder
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dest_item: IShellItem =
            match SHCreateItemFromParsingName(PCWSTR(dest_wide.as_ptr()), None) {
                Ok(i) => i,
                Err(_) => {
                    return ShellTransferOutcome::untracked(copy_items_with_shell(
                        paths,
                        dest_folder,
                        hwnd,
                    ))
                }
            };

        // Add each source item to the operation.
        for path in paths {
            let src_wide: Vec<u16> = path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let src_item: IShellItem =
                match SHCreateItemFromParsingName(PCWSTR(src_wide.as_ptr()), None) {
                    Ok(i) => i,
                    Err(_) => {
                        return ShellTransferOutcome::untracked(copy_items_with_shell(
                            paths,
                            dest_folder,
                            hwnd,
                        ))
                    }
                };

            if file_op.CopyItem(&src_item, &dest_item, None, None).is_err() {
                return ShellTransferOutcome::untracked(copy_items_with_shell(
                    paths,
                    dest_folder,
                    hwnd,
                ));
            }
        }

        perform_with_occupancy(&file_op, paths, occupied)
    }
}

/// How a recycle confirms with the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecycleConfirmation {
    /// Shell asks as Explorer does, following the Recycle Bin settings, and
    /// warns before deleting anything for good.
    Shell,
    /// The caller already asked; Shell asks again only before deleting an
    /// item for good that cannot be recycled.
    AlreadyConfirmed,
}

/// Every recycle warns before deleting for good: the warning overrides
/// `FOF_NOCONFIRMATION` for items the Recycle Bin cannot take.
fn recycle_flags(confirmation: RecycleConfirmation) -> FILEOPERATION_FLAGS {
    let confirm = match confirmation {
        RecycleConfirmation::Shell => FILEOPERATION_FLAGS(0),
        RecycleConfirmation::AlreadyConfirmed => FOF_NOCONFIRMATION,
    };
    confirm | FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_WANTNUKEWARNING
}

/// Sends `paths` to the Recycle Bin and reports each one's bin entry, or
/// `None` when `IFileOperation` is unavailable and the caller must use its
/// untracked Shell fallback.
pub fn recycle_items_with_file_op(
    paths: &[PathBuf],
    hwnd: HWND,
    confirmation: RecycleConfirmation,
) -> Option<ShellTransferOutcome> {
    if paths.is_empty() {
        return Some(ShellTransferOutcome::untracked(false));
    }
    let flags = recycle_flags(confirmation);
    let _com = FileOpComGuard::init();
    unsafe {
        let file_op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).ok()?;
        let _ = file_op.SetOwnerWindow(hwnd);
        file_op.SetOperationFlags(flags).ok()?;
        for path in paths {
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
            file_op.DeleteItem(&item, None).ok()?;
        }
        Some(perform_tracked(&file_op, paths))
    }
}

/// Robust move using IFileOperation (supports virtual paths like ZIP items).
pub fn move_item_with_file_op(path: &Path, dest_folder: &Path, hwnd: HWND) -> ShellTransferOutcome {
    move_item_with_occupancy(path, dest_folder, hwnd, None)
}

pub(crate) fn move_item_with_occupancy(
    path: &Path,
    dest_folder: &Path,
    hwnd: HWND,
    occupied: Option<&mut HashSet<String>>,
) -> ShellTransferOutcome {
    // Skip if moving to same folder.
    if let Some(parent) = path.parent() {
        if parent == dest_folder {
            return ShellTransferOutcome::untracked(false);
        }
    }

    let _com = FileOpComGuard::init();
    unsafe {
        // Use IFileOperation for modern Shell features.
        let file_op: IFileOperation = match CoCreateInstance(&FileOperation, None, CLSCTX_ALL) {
            Ok(op) => op,
            Err(_) => {
                return ShellTransferOutcome::untracked(move_item_with_shell(
                    path,
                    dest_folder,
                    hwnd,
                ))
            }
        };

        let _ = file_op.SetOwnerWindow(hwnd);
        let _ = file_op.SetOperationFlags(FOF_ALLOWUNDO | FOF_WANTNUKEWARNING);

        let src_wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let src_item: IShellItem =
            match SHCreateItemFromParsingName(PCWSTR(src_wide.as_ptr()), None) {
                Ok(i) => i,
                Err(_) => {
                    return ShellTransferOutcome::untracked(move_item_with_shell(
                        path,
                        dest_folder,
                        hwnd,
                    ))
                }
            };

        let dest_wide: Vec<u16> = dest_folder
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dest_item: IShellItem =
            match SHCreateItemFromParsingName(PCWSTR(dest_wide.as_ptr()), None) {
                Ok(i) => i,
                Err(_) => {
                    return ShellTransferOutcome::untracked(move_item_with_shell(
                        path,
                        dest_folder,
                        hwnd,
                    ))
                }
            };

        if file_op.MoveItem(&src_item, &dest_item, None, None).is_err() {
            return ShellTransferOutcome::untracked(move_item_with_shell(path, dest_folder, hwnd));
        }

        perform_with_occupancy(
            &file_op,
            std::slice::from_ref(&path.to_path_buf()),
            occupied,
        )
    }
}

/// Robust move of multiple items using IFileOperation (supports virtual paths like ZIP items).
pub fn move_items_with_file_op(
    paths: &[PathBuf],
    dest_folder: &Path,
    hwnd: HWND,
) -> ShellTransferOutcome {
    move_items_with_occupancy(paths, dest_folder, hwnd, None)
}

pub(crate) fn move_items_with_occupancy(
    paths: &[PathBuf],
    dest_folder: &Path,
    hwnd: HWND,
    occupied: Option<&mut HashSet<String>>,
) -> ShellTransferOutcome {
    if paths.is_empty() {
        return ShellTransferOutcome::untracked(false);
    }

    let _com = FileOpComGuard::init();
    unsafe {
        // Use IFileOperation for modern Shell features.
        let file_op: IFileOperation = match CoCreateInstance(&FileOperation, None, CLSCTX_ALL) {
            Ok(op) => op,
            Err(_) => {
                return ShellTransferOutcome::untracked(move_items_with_shell(
                    paths,
                    dest_folder,
                    hwnd,
                ))
            }
        };

        let _ = file_op.SetOwnerWindow(hwnd);
        let _ = file_op.SetOperationFlags(FOF_ALLOWUNDO | FOF_WANTNUKEWARNING);

        // Get destination as IShellItem.
        let dest_wide: Vec<u16> = dest_folder
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dest_item: IShellItem =
            match SHCreateItemFromParsingName(PCWSTR(dest_wide.as_ptr()), None) {
                Ok(i) => i,
                Err(_) => {
                    return ShellTransferOutcome::untracked(move_items_with_shell(
                        paths,
                        dest_folder,
                        hwnd,
                    ))
                }
            };

        // Add each source item to the operation.
        for path in paths {
            // Skip if moving to same folder.
            if let Some(parent) = path.parent() {
                if parent == dest_folder {
                    continue;
                }
            }

            let src_wide: Vec<u16> = path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let src_item: IShellItem =
                match SHCreateItemFromParsingName(PCWSTR(src_wide.as_ptr()), None) {
                    Ok(i) => i,
                    Err(_) => {
                        return ShellTransferOutcome::untracked(move_items_with_shell(
                            paths,
                            dest_folder,
                            hwnd,
                        ))
                    }
                };

            if file_op.MoveItem(&src_item, &dest_item, None, None).is_err() {
                return ShellTransferOutcome::untracked(move_items_with_shell(
                    paths,
                    dest_folder,
                    hwnd,
                ));
            }
        }

        perform_with_occupancy(&file_op, paths, occupied)
    }
}

#[cfg(test)]
mod recycle_flag_tests {
    use super::*;

    #[test]
    fn every_recycle_warns_before_deleting_for_good() {
        for confirmation in [
            RecycleConfirmation::Shell,
            RecycleConfirmation::AlreadyConfirmed,
        ] {
            let flags = recycle_flags(confirmation);
            assert_eq!(flags & FOF_WANTNUKEWARNING, FOF_WANTNUKEWARNING);
            assert_eq!(flags & FOF_ALLOWUNDO, FOF_ALLOWUNDO);
        }
        let confirmed = recycle_flags(RecycleConfirmation::AlreadyConfirmed);
        assert_eq!(confirmed & FOF_NOCONFIRMATION, FOF_NOCONFIRMATION);
        let shell = recycle_flags(RecycleConfirmation::Shell);
        assert_eq!(shell & FOF_NOCONFIRMATION, FILEOPERATION_FLAGS(0));
    }
}
