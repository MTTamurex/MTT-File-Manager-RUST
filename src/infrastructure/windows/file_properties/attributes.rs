//! Reading and changing file attributes, NTFS compression and EFS encryption.
use super::wide;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_NOT_SUPPORTED;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, DecryptFileW, EncryptFileW, GetVolumeInformationW, SetFileAttributesW,
    FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_ENCRYPTED,
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
    FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
    FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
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
    pub fn for_path(path: &Path) -> Self {
        let Some(root) = super::general::volume_root(path) else {
            return Self::default();
        };
        let mut flags = 0u32;
        // SAFETY: NUL-terminated root; only the flags are requested.
        let ok = unsafe {
            GetVolumeInformationW(
                PCWSTR(root.as_ptr()),
                None,
                None,
                None,
                Some(&mut flags),
                None,
            )
            .is_ok()
        };
        Self {
            compression: ok && flags & FILE_FILE_COMPRESSION != 0,
            encryption: ok && flags & FILE_SUPPORTS_ENCRYPTION != 0,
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

/// Applies `change` to each path, and to everything under folders when `recursive`.
/// Links and junctions are changed themselves but never followed.
pub fn apply_all(
    paths: &[std::path::PathBuf],
    change: &AttributeChange,
    recursive: bool,
    cancel: &AtomicBool,
) -> ApplySummary {
    let mut summary = ApplySummary::default();
    for path in paths {
        if cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            return summary;
        }
        summary.record(apply(path, change));
        if recursive && is_plain_dir(path) {
            for entry in walkdir::WalkDir::new(path)
                .min_depth(1)
                .follow_links(false)
                .into_iter()
                .filter_entry(|entry| entry.depth() == 0 || !is_reparse(entry.path()))
            {
                if cancel.load(Ordering::Relaxed) {
                    summary.cancelled = true;
                    return summary;
                }
                match entry {
                    Ok(entry) => summary.record(apply(entry.path(), change)),
                    Err(error) => summary.record(Err(error.to_string())),
                }
            }
        }
    }
    summary
}

fn is_plain_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir()) && !is_reparse(path)
}

fn is_reparse(path: &Path) -> bool {
    Attributes::read(path).is_ok_and(|attributes| attributes.reparse_point)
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
    // Both would change the item a link points to, not the link.
    if state.reparse_point {
        return Err(windows::core::Error::from(ERROR_NOT_SUPPORTED.to_hresult()).message());
    }
    // Compression and encryption need write access: lift read-only meanwhile.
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
    // The two exclude each other: undo one before turning the other on.
    if wants_encrypted == Some(true) && state.compressed {
        set_compression(path, false)?;
    }
    if wants_compressed == Some(true) && state.encrypted {
        set_encryption(path, false)?;
    }
    if let Some(on) = wants_encrypted {
        set_encryption(path, on)?;
    }
    if let Some(on) = wants_compressed {
        set_compression(path, on)?;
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

fn set_compression(path: &Path, on: bool) -> Result<(), String> {
    let name = wide::path(path);
    // SAFETY: NUL-terminated path; the handle is closed by OwnedHandle.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(name.as_ptr()),
            (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }
    .map_err(|error| error.message())?;
    let handle = super::super::owned_handle::OwnedHandle::new(handle)
        .ok_or_else(|| "invalid handle".to_string())?;
    // COMPRESSION_FORMAT_DEFAULT = 1, COMPRESSION_FORMAT_NONE = 0.
    let format: u16 = u16::from(on);
    let mut returned = 0u32;
    // SAFETY: the input buffer is a live u16 of the declared size.
    unsafe {
        DeviceIoControl(
            handle.as_raw(),
            FSCTL_SET_COMPRESSION,
            Some(std::ptr::from_ref(&format).cast()),
            std::mem::size_of::<u16>() as u32,
            None,
            0,
            Some(&mut returned),
            None,
        )
    }
    .map_err(|error| error.message())
}

fn set_encryption(path: &Path, on: bool) -> Result<(), String> {
    let name = wide::path(path);
    // SAFETY: NUL-terminated path.
    unsafe {
        if on {
            EncryptFileW(PCWSTR(name.as_ptr()))
        } else {
            DecryptFileW(PCWSTR(name.as_ptr()), None)
        }
    }
    .map_err(|error| error.message())
}

/// Removes the downloaded-from-the-internet mark.
pub fn unblock(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(super::general::zone_stream(path)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(test)]
#[path = "attributes_tests.rs"]
mod tests;
