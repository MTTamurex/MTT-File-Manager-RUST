use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, Prefix};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, HANDLE, MAX_PATH};
use windows::Win32::Globalization::{
    CompareStringOrdinal, CSTR_EQUAL, CSTR_GREATER_THAN, CSTR_LESS_THAN,
};
use windows::Win32::Storage::FileSystem::{
    FileCaseSensitiveInfo, FindClose, FindFirstFileW, GetFileInformationByHandleEx, MoveFileExW,
    FILE_CASE_SENSITIVE_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, MOVE_FILE_FLAGS,
    WIN32_FIND_DATAW,
};

/// Groups Windows paths using the same ordinal comparison as case-only
/// renames. Unicode lowercase conversion would merge some distinct names.
pub(crate) struct RenameDestinationKey(Vec<u16>);

impl RenameDestinationKey {
    pub(crate) fn new(path: &Path) -> Self {
        Self(path.as_os_str().encode_wide().collect())
    }
}

impl Ord for RenameDestinationKey {
    fn cmp(&self, other: &Self) -> Ordering {
        compare_ignoring_case(&self.0, &other.0)
    }
}

impl PartialOrd for RenameDestinationKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for RenameDestinationKey {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for RenameDestinationKey {}

fn compare_ignoring_case(left: &[u16], right: &[u16]) -> Ordering {
    // SAFETY: Both slices provide the buffers and lengths for the comparison.
    match unsafe { CompareStringOrdinal(left, right, true) } {
        CSTR_LESS_THAN => Ordering::Less,
        CSTR_EQUAL => Ordering::Equal,
        CSTR_GREATER_THAN => Ordering::Greater,
        _ => left.cmp(right),
    }
}

pub(crate) fn directory_is_case_sensitive(path: &Path) -> bool {
    const FILE_CS_FLAG_CASE_SENSITIVE_DIR: u32 = 1;

    let Ok(directory) = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
    else {
        return false;
    };
    let mut info = FILE_CASE_SENSITIVE_INFO::default();
    // SAFETY: The directory handle remains open and info is a writable buffer
    // of the size required by FileCaseSensitiveInfo.
    let read = unsafe {
        GetFileInformationByHandleEx(
            HANDLE(directory.as_raw_handle()),
            FileCaseSensitiveInfo,
            (&mut info as *mut FILE_CASE_SENSITIVE_INFO).cast(),
            std::mem::size_of::<FILE_CASE_SENSITIVE_INFO>() as u32,
        )
    };
    read.is_ok() && info.Flags & FILE_CS_FLAG_CASE_SENSITIVE_DIR != 0
}

pub(super) fn is_case_only_rename(path: &Path, new_path: &Path) -> bool {
    if path.as_os_str() == new_path.as_os_str() || path.parent() != new_path.parent() {
        return false;
    }
    let Some((old_name, new_name)) = path.file_name().zip(new_path.file_name()) else {
        return false;
    };
    let old_name: Vec<_> = old_name.encode_wide().collect();
    let new_name: Vec<_> = new_name.encode_wide().collect();
    compare_ignoring_case(&old_name, &new_name).is_eq()
}

fn wide_path(path: &Path) -> std::io::Result<Vec<u16>> {
    let absolute = std::path::absolute(path)?;
    let (prefix, skip) = match absolute.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(_) => (r"\\?\", 0),
            Prefix::UNC(..) => (r"\\?\UNC\", 2),
            _ => ("", 0),
        },
        _ => ("", 0),
    };
    Ok(prefix
        .encode_utf16()
        .chain(absolute.as_os_str().encode_wide().skip(skip))
        .chain(std::iter::once(0))
        .collect())
}

/// The batch worker uses the shell's undo-capable rename except for case-only
/// changes, which use extended paths with MoveFileExW.
pub(crate) fn batch_rename_path_lengths_supported(source: &Path, destination: &Path) -> bool {
    let paths = [source, destination];
    if paths
        .iter()
        .all(|path| path.as_os_str().encode_wide().count() < MAX_PATH as usize)
    {
        return true;
    }
    is_case_only_rename(source, destination)
        && paths
            .iter()
            .all(|path| wide_path(path).is_ok_and(|wide| wide.len() <= 32_767))
}

/// Resolves the spelling of a single directory entry without following links.
fn stored_name(path: &Path) -> io::Result<OsString> {
    let path = wide_path(path)?;
    let mut entry = WIN32_FIND_DATAW::default();
    // SAFETY: path is NUL-terminated and entry is a writable output buffer.
    let handle =
        unsafe { FindFirstFileW(PCWSTR(path.as_ptr()), &mut entry) }.map_err(
            |error| match error.code() {
                code if code == ERROR_FILE_NOT_FOUND.to_hresult() => ErrorKind::NotFound.into(),
                code if code == ERROR_PATH_NOT_FOUND.to_hresult() => ErrorKind::NotFound.into(),
                _ => io::Error::other(error),
            },
        )?;
    // SAFETY: handle is owned here and is no longer used after this call.
    let _ = unsafe { FindClose(handle) };
    let name = entry
        .cFileName
        .split(|&c| c == 0)
        .next()
        .unwrap_or_default();
    Ok(OsString::from_wide(name))
}

pub(crate) fn batch_rename_source_available(source: &Path) -> bool {
    // Rename the directory entry itself, including a link whose target is missing.
    source.symlink_metadata().is_ok()
}

pub(crate) fn rename_destination_unavailable(source: &Path, destination: &Path) -> bool {
    if !is_case_only_rename(source, destination) {
        // A dangling link occupies its name. Access and network errors must
        // not authorize a rename.
        return !matches!(
            std::fs::symlink_metadata(destination),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
        );
    }

    match stored_name(destination) {
        // A path differing only in case can name the original entry. Compare
        // the stored names rather than file IDs, so distinct hard links count
        // as separate directory entries even when they point to one file.
        Ok(target) => stored_name(source).map_or(true, |entry| entry != target),
        Err(error) => error.kind() != ErrorKind::NotFound,
    }
}

pub(super) fn rename_without_replacement(path: &Path, new_path: &Path) -> bool {
    let (Ok(from), Ok(to)) = (wide_path(path), wide_path(new_path)) else {
        return false;
    };
    // SAFETY: Both buffers are NUL-terminated and live for the call.
    // Without MOVEFILE_REPLACE_EXISTING Windows rejects a distinct target.
    unsafe {
        MoveFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            MOVE_FILE_FLAGS(0),
        )
    }
    .is_ok()
}
use std::cmp::Ordering;
