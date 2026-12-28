//! Windows shell operations.

mod context_menu;
mod file_op;
mod organizer_move;
mod recycle_single;
mod rename_paths;
mod search_delete;
mod shfile_ops;
mod transfer_tracking;
mod undo_move;
pub(crate) use rename_paths::{
    batch_rename_path_lengths_supported, batch_rename_source_available,
    directory_is_case_sensitive, rename_destination_unavailable, RenameDestinationKey,
};
pub(crate) use shfile_ops::rename_to_with_shell_after_destination_check;
pub(crate) use transfer_tracking::comparable_path;
pub use transfer_tracking::ShellTransferOutcome;
pub(crate) use undo_move::identity_of as item_identity_from_handle;
pub use undo_move::{item_identity, move_back, MoveBackError};
mod working_directory;

use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

pub use context_menu::{
    open_with_dialog, open_with_shell, show_shell_context_menu, ContextMenuResult,
};
pub use file_op::{
    copy_item_with_file_op, copy_items_with_file_op, move_item_with_file_op,
    move_items_with_file_op, recycle_items_with_file_op, RecycleConfirmation,
};
pub(crate) use file_op::{
    copy_item_with_occupancy, copy_items_with_occupancy, move_item_with_occupancy,
    move_items_with_occupancy,
};
pub(crate) use organizer_move::{
    final_path_from_file, move_organizer_file_without_replace_journaled,
    remove_organizer_file_if_matches,
};
pub use organizer_move::{
    move_file_without_replace, move_organizer_file_without_replace,
    move_organizer_file_without_replace_guarded_by, organizer_file_snapshot, OrganizerFileSnapshot,
};
pub(crate) use recycle_single::recycle_single_item_if;
pub use recycle_single::{recycle_single_item, RecycleSingleError};
pub(crate) use search_delete::delete_search_selection;
pub use shfile_ops::{
    copy_item_with_shell, copy_items_with_shell, delete_item_with_shell,
    delete_items_permanently_with_shell, delete_items_with_shell, delete_single_permanently_silent,
    move_item_with_shell, move_items_with_shell, rename_item_with_shell,
};

/// Delete the opened file or empty directory on close. For a read-only
/// cache entry, leave the attribute of any other hard links untouched.
pub(crate) fn delete_checked_entry(file: &std::fs::File, read_only: bool) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FileDispositionInfoEx, SetFileInformationByHandle, FILE_DISPOSITION_FLAG_DELETE,
        FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_INFO_EX,
        FILE_DISPOSITION_INFO_EX_FLAGS,
    };

    if !read_only {
        return organizer_move::mark_file_for_deletion(file);
    }
    let disposition = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_INFO_EX_FLAGS(
            FILE_DISPOSITION_FLAG_DELETE.0 | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0,
        ),
    };
    // SAFETY: the checked handle and the matching disposition buffer are
    // valid for this call. No path is resolved again on error.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfoEx,
            std::ptr::addr_of!(disposition).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
        .map_err(|_| std::io::Error::last_os_error())
    }
}

/// Creates a hidden, unowned top-level popup window used as the owner for Shell
/// file-operation progress dialogs (copy, move, delete).
///
/// By giving Shell dialogs this invisible proxy as their owner instead of the
/// real app window, we prevent the Shell from disabling the app window while a
/// long operation (e.g. a large move/copy) is running or being cancelled.
/// The proxy has no owner (`hwndParent = None`), so disabling it does not
/// cascade to the app window.
///
/// The window is 0x0, never shown, and excluded from the taskbar/Alt+Tab
/// via `WS_EX_TOOLWINDOW`. It lives for the entire process lifetime.
///
/// **Must be called on the same thread that will pass the returned HWND to
/// Shell file-operation APIs.** This ensures the proxy window and the Shell
/// progress dialog are on the same thread, avoiding cross-thread
/// `SendMessage` marshaling that can cause UI thread starvation.
pub fn create_shell_op_proxy_window() -> Option<HWND> {
    let class_name: Vec<u16> = "STATIC\0".encode_utf16().collect();

    unsafe {
        match CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            PCWSTR(class_name.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        ) {
            Ok(h) if !h.is_invalid() => Some(h),
            _ => None,
        }
    }
}
