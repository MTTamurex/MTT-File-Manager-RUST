use super::rename_paths::{is_case_only_rename, rename_without_replacement};
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::*;

/// Same-folder copies must create a new name rather than target the original.
pub(super) fn copy_operation_flags(paths: &[PathBuf], destination: &Path) -> FILEOPERATION_FLAGS {
    let destination =
        std::fs::canonicalize(destination).unwrap_or_else(|_| destination.to_path_buf());
    let same_folder = paths.iter().filter_map(|path| path.parent()).any(|parent| {
        let parent = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        parent
            .to_string_lossy()
            .eq_ignore_ascii_case(&destination.to_string_lossy())
    });
    if same_folder {
        FOF_ALLOWUNDO | FOF_RENAMEONCOLLISION
    } else {
        FOF_ALLOWUNDO
    }
}

/// Helper to create a double-null-terminated wide string (required by SHFileOperation).
fn to_double_null_terminated(s: &str) -> Vec<u16> {
    s.encode_utf16()
        .chain(std::iter::once(0))
        .chain(std::iter::once(0))
        .collect()
}

/// Helper to create a double-null-terminated wide string buffer from multiple paths.
fn paths_to_double_null_terminated(paths: &[PathBuf]) -> Vec<u16> {
    let mut buffer = Vec::new();
    for path in paths {
        let path_str = path.to_string_lossy();
        buffer.extend(path_str.encode_utf16());
        buffer.push(0); // Null separator
    }
    buffer.push(0); // Double null terminator
    buffer
}

/// Deletes a file or directory using Windows Shell (moves to Recycle Bin by default).
/// Returns true if operation was successful (not cancelled).
pub fn delete_item_with_shell(path: &Path, hwnd: HWND) -> bool {
    let path_str = path.to_string_lossy();
    let from_vec = to_double_null_terminated(&path_str);

    let mut op = SHFILEOPSTRUCTW {
        hwnd,
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from_vec.as_ptr()),
        pTo: PCWSTR::default(),
        fFlags: (FOF_ALLOWUNDO | FOF_WANTNUKEWARNING).0 as u16,
        ..Default::default()
    };

    // SAFETY: op is initialized with valid double-null terminated string.
    let result = unsafe { SHFileOperationW(&mut op) };

    // Result 0 means success. fAnyOperationsAborted is set if user cancelled.
    result == 0 && op.fAnyOperationsAborted.0 == 0
}

/// Deletes multiple files or directories using Windows Shell (moves to Recycle Bin by default).
/// Returns true if operation was successful (not cancelled).
pub fn delete_items_with_shell(paths: &[PathBuf], hwnd: HWND) -> bool {
    if paths.is_empty() {
        return false;
    }

    let from_vec = paths_to_double_null_terminated(paths);

    let mut op = SHFILEOPSTRUCTW {
        hwnd,
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from_vec.as_ptr()),
        pTo: PCWSTR::default(),
        fFlags: (FOF_ALLOWUNDO | FOF_WANTNUKEWARNING).0 as u16,
        ..Default::default()
    };

    // SAFETY: op is initialized with valid double-null terminated string buffer.
    let result = unsafe { SHFileOperationW(&mut op) };

    // Result 0 means success. fAnyOperationsAborted is set if user cancelled.
    result == 0 && op.fAnyOperationsAborted.0 == 0
}

/// Permanently deletes multiple files using Windows Shell (without recycle bin, with confirmation dialog).
/// Equivalent to Explorer Shift+Delete.
/// Returns true if operation was successful (not cancelled).
pub fn delete_items_permanently_with_shell(paths: &[PathBuf], hwnd: HWND) -> bool {
    if paths.is_empty() {
        return false;
    }

    let from_vec = paths_to_double_null_terminated(paths);

    let mut op = SHFILEOPSTRUCTW {
        hwnd,
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from_vec.as_ptr()),
        pTo: PCWSTR::default(),
        // Without FOF_ALLOWUNDO = permanent deletion
        // FOF_WANTNUKEWARNING = native Windows "are you sure?" dialog
        fFlags: FOF_WANTNUKEWARNING.0 as u16,
        ..Default::default()
    };

    // SAFETY: op is initialized with valid double-null terminated string buffer.
    let result = unsafe { SHFileOperationW(&mut op) };

    result == 0 && op.fAnyOperationsAborted.0 == 0
}

fn single_permanent_flags() -> FILEOPERATION_FLAGS {
    // A saved web page and its asset folder are separate review selections.
    FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_NO_CONNECTED_ELEMENTS
}

/// Permanently deletes exactly one item with no native UI (silent,
/// auto-confirm, no error dialogs). `Err` carries the `SHFileOperationW`
/// return code. Reviewed cleanup items use their checked handles instead.
pub fn delete_single_permanently_silent(path: &Path, hwnd: HWND) -> Result<(), i32> {
    use std::os::windows::ffi::OsStrExt;
    let from_vec: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();

    let mut op = SHFILEOPSTRUCTW {
        hwnd,
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from_vec.as_ptr()),
        pTo: PCWSTR::default(),
        fFlags: single_permanent_flags().0 as u16,
        ..Default::default()
    };

    // SAFETY: op is initialized with valid double-null terminated string.
    let result = unsafe { SHFileOperationW(&mut op) };

    if result == 0 && op.fAnyOperationsAborted.0 == 0 {
        Ok(())
    } else {
        Err(result)
    }
}

/// Renames a file or directory using Windows Shell.
/// Returns true if operation was successful.
pub fn rename_item_with_shell(path: &Path, new_name: &str, hwnd: HWND) -> bool {
    let parent = match path.parent() {
        Some(p) => p,
        None => return false,
    };

    let new_path = parent.join(new_name);
    // If destination exists, avoid merge/replace side-effects from FO_RENAME.
    if new_path.exists() && !is_case_only_rename(path, &new_path) {
        return false;
    }

    rename_to_with_shell_after_destination_check(path, &new_path, hwnd)
}

/// Runs the rename after the caller has checked the destination.
pub(crate) fn rename_to_with_shell_after_destination_check(
    path: &Path,
    new_path: &Path,
    hwnd: HWND,
) -> bool {
    // FO_RENAME rejects case-only path changes because the destination already
    // resolves to the same entry on case-insensitive filesystems. Use the file
    // system rename directly for this narrow case, then let the app trigger its
    // normal folder reload on success.
    if is_case_only_rename(path, new_path) {
        return rename_without_replacement(path, new_path);
    }

    let from_str = path.to_string_lossy();
    let to_str = new_path.to_string_lossy();

    let from_vec = to_double_null_terminated(&from_str);
    let to_vec = to_double_null_terminated(&to_str);

    let mut op = SHFILEOPSTRUCTW {
        hwnd,
        wFunc: FO_RENAME,
        pFrom: PCWSTR(from_vec.as_ptr()),
        pTo: PCWSTR(to_vec.as_ptr()),
        // Keep undo support and allow normal Windows error dialogs.
        fFlags: (FOF_ALLOWUNDO).0 as u16,
        ..Default::default()
    };

    // SAFETY: op is initialized with valid double-null terminated strings.
    let result = unsafe { SHFileOperationW(&mut op) };
    result == 0 && op.fAnyOperationsAborted.0 == 0
}

/// Copies multiple files/directories to a destination using a single Windows Shell operation.
/// This produces a single progress dialog for all files (batch behavior).
pub fn copy_items_with_shell(paths: &[PathBuf], dest_folder: &Path, hwnd: HWND) -> bool {
    if paths.is_empty() {
        return false;
    }
    if paths.len() == 1 {
        return copy_item_with_shell(&paths[0], dest_folder, hwnd);
    }

    let from_vec = paths_to_double_null_terminated(paths);
    let to_str = dest_folder.to_string_lossy();
    let to_vec = to_double_null_terminated(&to_str);

    let mut op = SHFILEOPSTRUCTW {
        hwnd,
        wFunc: FO_COPY,
        pFrom: PCWSTR(from_vec.as_ptr()),
        pTo: PCWSTR(to_vec.as_ptr()),
        fFlags: copy_operation_flags(paths, dest_folder).0 as u16,
        ..Default::default()
    };

    let result = unsafe { SHFileOperationW(&mut op) };
    result == 0 && op.fAnyOperationsAborted.0 == 0
}

/// Moves multiple files/directories to a destination using a single Windows Shell operation.
/// This produces a single progress dialog for all files (batch behavior).
pub fn move_items_with_shell(paths: &[PathBuf], dest_folder: &Path, hwnd: HWND) -> bool {
    if paths.is_empty() {
        return false;
    }
    if paths.len() == 1 {
        return move_item_with_shell(&paths[0], dest_folder, hwnd);
    }

    let from_vec = paths_to_double_null_terminated(paths);
    let to_str = dest_folder.to_string_lossy();
    let to_vec = to_double_null_terminated(&to_str);

    let mut op = SHFILEOPSTRUCTW {
        hwnd,
        wFunc: FO_MOVE,
        pFrom: PCWSTR(from_vec.as_ptr()),
        pTo: PCWSTR(to_vec.as_ptr()),
        fFlags: (FOF_ALLOWUNDO).0 as u16,
        ..Default::default()
    };

    let result = unsafe { SHFileOperationW(&mut op) };
    result == 0 && op.fAnyOperationsAborted.0 == 0
}

/// Copies a file or directory using Windows Shell.
/// Returns true if operation was successful.
pub fn copy_item_with_shell(path: &Path, dest_folder: &Path, hwnd: HWND) -> bool {
    let from_str = path.to_string_lossy();
    let to_str = dest_folder.to_string_lossy();

    let from_vec = to_double_null_terminated(&from_str);
    let to_vec = to_double_null_terminated(&to_str);

    let mut op = SHFILEOPSTRUCTW {
        hwnd,
        wFunc: FO_COPY,
        pFrom: PCWSTR(from_vec.as_ptr()),
        pTo: PCWSTR(to_vec.as_ptr()),
        fFlags: copy_operation_flags(&[path.to_path_buf()], dest_folder).0 as u16,
        ..Default::default()
    };

    // SAFETY: op is initialized with valid double-null terminated string.
    let result = unsafe { SHFileOperationW(&mut op) };
    result == 0 && op.fAnyOperationsAborted.0 == 0
}

/// Moves a file or directory using Windows Shell.
/// Returns true if operation was successful.
pub fn move_item_with_shell(path: &Path, dest_folder: &Path, hwnd: HWND) -> bool {
    // Skip if moving to same folder.
    if let Some(parent) = path.parent() {
        if parent == dest_folder {
            return false;
        }
    }

    let from_str = path.to_string_lossy();
    let to_str = dest_folder.to_string_lossy();

    let from_vec = to_double_null_terminated(&from_str);
    let to_vec = to_double_null_terminated(&to_str);

    let mut op = SHFILEOPSTRUCTW {
        hwnd,
        wFunc: FO_MOVE,
        pFrom: PCWSTR(from_vec.as_ptr()),
        pTo: PCWSTR(to_vec.as_ptr()),
        fFlags: (FOF_ALLOWUNDO).0 as u16,
        ..Default::default()
    };

    // SAFETY: op is initialized with valid double-null terminated string.
    let result = unsafe { SHFileOperationW(&mut op) };
    result == 0 && op.fAnyOperationsAborted.0 == 0
}

#[cfg(test)]
mod tests {
    use super::{is_case_only_rename, rename_without_replacement};
    use std::path::Path;

    #[test]
    fn cleanup_permanent_delete_excludes_unselected_connected_items() {
        use windows::Win32::UI::Shell::{FOF_ALLOWUNDO, FOF_NO_CONNECTED_ELEMENTS};

        let flags = super::single_permanent_flags().0 as u16;
        assert_ne!(flags & FOF_NO_CONNECTED_ELEMENTS.0 as u16, 0);
        assert_eq!(flags & FOF_ALLOWUNDO.0 as u16, 0);
    }

    #[test]
    fn detects_case_only_rename() {
        let current = Path::new(r"C:\Temp\teste 1.txt");
        let renamed = Path::new(r"C:\Temp\Teste 1.txt");

        assert!(is_case_only_rename(current, renamed));
    }

    #[test]
    fn case_only_rename_changes_the_stored_spelling() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("file.txt");
        let destination = dir.path().join("File.txt");
        std::fs::write(&source, b"source").unwrap();

        assert!(rename_without_replacement(&source, &destination));
        let entry = dir.path().read_dir().unwrap().next().unwrap().unwrap();
        assert_eq!(entry.file_name(), "File.txt");
        assert_eq!(std::fs::read(destination).unwrap(), b"source");
    }

    #[test]
    fn rename_without_replacement_leaves_a_distinct_destination_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.txt");
        let destination = dir.path().join("target.txt");
        std::fs::write(&source, b"source").unwrap();
        std::fs::write(&destination, b"target").unwrap();

        assert!(!rename_without_replacement(&source, &destination));
        assert_eq!(std::fs::read(source).unwrap(), b"source");
        assert_eq!(std::fs::read(destination).unwrap(), b"target");
    }

    #[test]
    fn ignores_exact_same_path() {
        let current = Path::new(r"C:\Temp\teste 1.txt");
        let renamed = Path::new(r"C:\Temp\teste 1.txt");

        assert!(!is_case_only_rename(current, renamed));
    }

    #[test]
    fn ignores_distinct_target_path() {
        let current = Path::new(r"C:\Temp\teste 1.txt");
        let renamed = Path::new(r"C:\Temp\teste 2.txt");

        assert!(!is_case_only_rename(current, renamed));
    }
}
