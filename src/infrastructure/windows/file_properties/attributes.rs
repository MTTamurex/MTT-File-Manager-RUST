//! Reading and changing file attributes, NTFS compression and EFS encryption.
use super::wide;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_NOT_SUPPORTED, HANDLE};
use windows::Win32::Storage::FileSystem::{
    DecryptFileW, EncryptFileW, GetVolumeInformationByHandleW, SetFileAttributesW,
    COMPRESSION_FORMAT_DEFAULT, COMPRESSION_FORMAT_NONE, FILE_ATTRIBUTE_ARCHIVE,
    FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_ENCRYPTED,
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
    FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
    FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE,
};
use windows::Win32::System::Ioctl::FSCTL_SET_COMPRESSION;
use windows::Win32::System::SystemServices::{FILE_FILE_COMPRESSION, FILE_SUPPORTS_ENCRYPTION};
use windows::Win32::System::IO::DeviceIoControl;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attributes {
    pub read_only: bool,
    pub hidden: bool,
    pub system: bool,
    pub archive: bool,
    pub indexed: bool,
    pub compressed: bool,
    pub encrypted: bool,
    pub reparse_point: bool,
}

impl Attributes {
    pub fn from_raw(raw: u32) -> Self {
        let has = |flag: u32| raw & flag != 0;
        Self {
            read_only: has(FILE_ATTRIBUTE_READONLY.0),
            hidden: has(FILE_ATTRIBUTE_HIDDEN.0),
            system: has(FILE_ATTRIBUTE_SYSTEM.0),
            archive: has(FILE_ATTRIBUTE_ARCHIVE.0),
            indexed: !has(FILE_ATTRIBUTE_NOT_CONTENT_INDEXED.0),
            compressed: has(FILE_ATTRIBUTE_COMPRESSED.0),
            encrypted: has(FILE_ATTRIBUTE_ENCRYPTED.0),
            reparse_point: has(FILE_ATTRIBUTE_REPARSE_POINT.0),
        }
    }

    pub fn read(path: &Path) -> std::io::Result<Self> {
        Ok(Self::from_raw(
            std::fs::symlink_metadata(path)?.file_attributes(),
        ))
    }
}

/// Which advanced attributes the item's volume supports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VolumeSupport {
    pub compression: bool,
    pub encryption: bool,
}

impl VolumeSupport {
    /// Asks the volume through a handle to the item, so mounted folders and
    /// network paths answer for the volume the item really is on.
    pub fn for_path(path: &Path) -> Self {
        let Ok(item) = std::fs::OpenOptions::new()
            .access_mode(0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(path)
        else {
            return Self::default();
        };
        let mut flags = 0u32;
        // SAFETY: the handle is open; only the flags are requested.
        let answered = unsafe {
            GetVolumeInformationByHandleW(
                HANDLE(item.as_raw_handle()),
                None,
                None,
                None,
                Some(&mut flags),
                None,
            )
        }
        .is_ok();
        let has = |flag: u32| answered && flags & flag != 0;
        Self {
            compression: has(FILE_FILE_COMPRESSION),
            encryption: has(FILE_SUPPORTS_ENCRYPTION),
        }
    }
}

/// `None` leaves an attribute as it is on each item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AttributeChange {
    pub read_only: Option<bool>,
    pub hidden: Option<bool>,
    pub archive: Option<bool>,
    pub indexed: Option<bool>,
    pub compressed: Option<bool>,
    pub encrypted: Option<bool>,
}

impl AttributeChange {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, Default)]
pub struct ApplySummary {
    pub changed: u64,
    pub failed: u64,
    pub first_error: Option<String>,
    pub cancelled: bool,
}

impl ApplySummary {
    fn record(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => self.changed += 1,
            Err(error) => {
                self.failed += 1;
                self.first_error.get_or_insert(error);
            }
        }
    }
}

/// Applies `change` to each selected item and, when `recursive`, to all that a
/// selected folder contains. A link or junction met on the way gets the change
/// itself but is not entered: what it points to lies outside the selection.
pub fn apply_all(
    paths: &[PathBuf],
    change: &AttributeChange,
    recursive: bool,
    cancel: &AtomicBool,
) -> ApplySummary {
    let mut summary = ApplySummary::default();
    for path in paths {
        if cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }
        summary.record(apply(path, change));
        if recursive && enterable(path) {
            apply_inside(path, change, cancel, &mut summary);
            if summary.cancelled {
                break;
            }
        }
    }
    summary
}

/// Every item below `folder`, depth first, folders before their contents.
fn apply_inside(
    folder: &Path,
    change: &AttributeChange,
    cancel: &AtomicBool,
    summary: &mut ApplySummary,
) {
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) => {
                summary.record(Err(error.to_string()));
                continue;
            }
        };
        for entry in entries {
            if cancel.load(Ordering::Relaxed) {
                summary.cancelled = true;
                return;
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    summary.record(Err(error.to_string()));
                    continue;
                }
            };
            let path = entry.path();
            summary.record(apply(&path, change));
            // The listing already knows whether the entry is a real folder.
            let real_folder = entry.metadata().is_ok_and(|metadata| {
                let attributes = metadata.file_attributes();
                attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
                    && attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
            });
            if real_folder {
                folders.push(path);
            }
        }
    }
}

/// A real folder: not a file, and not a link or junction.
fn enterable(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| {
        metadata.is_dir() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
    })
}

pub fn apply(path: &Path, change: &AttributeChange) -> Result<(), String> {
    let current = std::fs::symlink_metadata(path)
        .map_err(|error| error.to_string())?
        .file_attributes();
    let state = Attributes::from_raw(current);
    let wants_compressed = change.compressed.filter(|&on| on != state.compressed);
    let wants_encrypted = change.encrypted.filter(|&on| on != state.encrypted);
    if wants_compressed.is_none() && wants_encrypted.is_none() {
        return set_raw(path, simple_attributes(current, change));
    }
    // EncryptFileW and the compression request act on what a link points to.
    if state.reparse_point {
        return Err(windows::core::Error::from(ERROR_NOT_SUPPORTED.to_hresult()).message());
    }
    // Both rewrite the file's data, which read-only forbids: lift it for now.
    if state.read_only {
        set_raw(path, current & !FILE_ATTRIBUTE_READONLY.0)?;
    }
    let result = change_contents_format(path, state, wants_compressed, wants_encrypted)
        .and_then(|()| set_raw(path, simple_attributes(current, change)));
    if result.is_err() && state.read_only {
        let _ = set_raw(
            path,
            simple_attributes(current, &AttributeChange::default()),
        );
    }
    result
}

fn change_contents_format(
    path: &Path,
    state: Attributes,
    wants_compressed: Option<bool>,
    wants_encrypted: Option<bool>,
) -> Result<(), String> {
    // NTFS never stores a file both compressed and encrypted.
    if wants_encrypted == Some(true) && state.compressed {
        compress(path, false)?;
    }
    if wants_compressed == Some(true) && state.encrypted {
        encrypt(path, false)?;
    }
    if let Some(on) = wants_encrypted {
        encrypt(path, on)?;
    }
    if let Some(on) = wants_compressed {
        compress(path, on)?;
    }
    Ok(())
}

/// Applies the attributes `SetFileAttributesW` accepts; the others keep their value.
fn simple_attributes(current: u32, change: &AttributeChange) -> u32 {
    let settable = FILE_ATTRIBUTE_READONLY.0
        | FILE_ATTRIBUTE_HIDDEN.0
        | FILE_ATTRIBUTE_SYSTEM.0
        | FILE_ATTRIBUTE_ARCHIVE.0
        | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED.0;
    let mut raw = current & settable;
    let mut toggle = |flag: u32, on: Option<bool>| match on {
        Some(true) => raw |= flag,
        Some(false) => raw &= !flag,
        None => {}
    };
    toggle(FILE_ATTRIBUTE_READONLY.0, change.read_only);
    toggle(FILE_ATTRIBUTE_HIDDEN.0, change.hidden);
    toggle(FILE_ATTRIBUTE_ARCHIVE.0, change.archive);
    toggle(
        FILE_ATTRIBUTE_NOT_CONTENT_INDEXED.0,
        change.indexed.map(|indexed| !indexed),
    );
    raw
}

fn set_raw(path: &Path, raw: u32) -> Result<(), String> {
    let name = wide::path(path);
    let raw = if raw == 0 {
        FILE_ATTRIBUTE_NORMAL.0
    } else {
        raw
    };
    // SAFETY: NUL-terminated path.
    unsafe { SetFileAttributesW(PCWSTR(name.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(raw)) }
        .map_err(|error| error.message())
}

/// NTFS compression on or off, through the file system's own request.
fn compress(path: &Path, on: bool) -> Result<(), String> {
    let item = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .map_err(|error| error.to_string())?;
    let format = if on {
        COMPRESSION_FORMAT_DEFAULT
    } else {
        COMPRESSION_FORMAT_NONE
    };
    let mut returned = 0u32;
    // SAFETY: the handle is open for writing; the input is one live u16.
    unsafe {
        DeviceIoControl(
            HANDLE(item.as_raw_handle()),
            FSCTL_SET_COMPRESSION,
            Some(std::ptr::from_ref(&format.0).cast()),
            std::mem::size_of::<u16>() as u32,
            None,
            0,
            Some(&mut returned),
            None,
        )
    }
    .map_err(|error| error.message())
}

/// EFS encryption on or off, for the signed-in user's key.
fn encrypt(path: &Path, on: bool) -> Result<(), String> {
    let name = wide::path(path);
    let name = PCWSTR(name.as_ptr());
    // SAFETY: NUL-terminated path, alive for the call.
    let result = unsafe {
        if on {
            EncryptFileW(name)
        } else {
            DecryptFileW(name, None)
        }
    };
    result.map_err(|error| error.message())
}

/// Removes the mark of the Web, as Explorer's "Unblock" does. A file that
/// carries none is already unblocked.
pub fn unblock(path: &Path) -> std::io::Result<()> {
    std::fs::remove_file(super::general::downloaded_mark(path)).or_else(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            Ok(())
        } else {
            Err(error)
        }
    })
}

#[cfg(test)]
#[path = "attributes_tests.rs"]
mod tests;
