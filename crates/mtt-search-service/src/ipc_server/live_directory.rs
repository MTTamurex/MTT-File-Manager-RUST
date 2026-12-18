//! Live (on-disk) validation of a directory before serving its indexed size.
//!
//! Windows compatibility junctions on the system drive deny *List folder* to
//! every account, including LocalSystem. A denied listing is permanent, so it
//! is reported as such instead of a transient failure the client would retry.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, E_ACCESSDENIED, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};

use crate::file_index::FRN_MASK;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Listing {
    Empty,
    NonEmpty,
    /// The directory identity was read, but enumerating it was denied.
    Denied,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LiveDirectory {
    pub(super) frn: u64,
    pub(super) serial: u32,
    pub(super) is_reparse: bool,
    pub(super) listing: Listing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LiveCheckError {
    pub(super) message: String,
    pub(super) access_denied: bool,
}

impl LiveCheckError {
    pub(super) fn other(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            access_denied: false,
        }
    }
}

#[inline]
fn file_index_to_frn(high: u32, low: u32) -> u64 {
    (((high as u64) << 32) | low as u64) & FRN_MASK
}

fn is_absolute_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn win32_error(context: &str, error: windows::core::Error) -> LiveCheckError {
    LiveCheckError {
        access_denied: error.code() == E_ACCESSDENIED,
        message: format!("{context} failed: {error}"),
    }
}

fn live_directory_identity(path: &str) -> Result<(u64, u32, bool), LiveCheckError> {
    struct HandleGuard(HANDLE);

    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    const FILE_READ_ATTRIBUTES: u32 = 0x0080;

    if !is_absolute_drive_path(path) {
        return Err(LiveCheckError::other("Path is not an absolute drive path"));
    }

    let path_wide: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let handle = unsafe {
        CreateFileW(
            PCWSTR(path_wide.as_ptr()),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(
                FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0,
            ),
            None,
        )
    }
    .map_err(|error| win32_error("CreateFileW", error))?;
    let _guard = HandleGuard(handle);

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        GetFileInformationByHandle(handle, &mut info)
            .map_err(|error| win32_error("GetFileInformationByHandle", error))?;
    }

    if info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0 {
        return Err(LiveCheckError::other("Path is not a directory"));
    }

    Ok((
        file_index_to_frn(info.nFileIndexHigh, info.nFileIndexLow),
        info.dwVolumeSerialNumber,
        info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0,
    ))
}

fn listing_from_io(result: std::io::Result<bool>) -> Result<Listing, LiveCheckError> {
    match result {
        Ok(true) => Ok(Listing::Empty),
        Ok(false) => Ok(Listing::NonEmpty),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Ok(Listing::Denied),
        Err(error) => Err(LiveCheckError::other(error.to_string())),
    }
}

fn live_directory_listing(path: &str) -> Result<Listing, LiveCheckError> {
    listing_from_io(
        std::fs::read_dir(path).and_then(|mut entries| match entries.next() {
            Some(Ok(_)) => Ok(false),
            Some(Err(error)) => Err(error),
            None => Ok(true),
        }),
    )
}

pub(super) fn inspect(path: &str) -> Result<LiveDirectory, LiveCheckError> {
    let (frn, serial, is_reparse) = live_directory_identity(path)?;
    let listing = live_directory_listing(path)?;
    Ok(LiveDirectory {
        frn,
        serial,
        is_reparse,
        listing,
    })
}

/// Service context first, then the client context. A result with a denied
/// listing still retries as the client, because private folders may be
/// listable only by the user. The best available inspection wins.
pub(super) fn inspect_with_fallback<P, F>(
    service_check: P,
    client_check: F,
) -> Result<LiveDirectory, LiveCheckError>
where
    P: FnOnce() -> Result<LiveDirectory, LiveCheckError>,
    F: FnOnce() -> Result<LiveDirectory, LiveCheckError>,
{
    let service = service_check();
    if matches!(&service, Ok(inspection) if inspection.listing != Listing::Denied) {
        return service;
    }

    let client = client_check();
    match (service, client) {
        (_, Ok(client)) if client.listing != Listing::Denied => Ok(client),
        (Ok(service), _) => Ok(service),
        (Err(_), Ok(client)) => Ok(client),
        (Err(service_error), Err(client_error)) => Err(LiveCheckError {
            access_denied: service_error.access_denied && client_error.access_denied,
            message: format!(
                "live validation failed as service: {}; client retry failed: {}",
                service_error.message, client_error.message
            ),
        }),
    }
}

/// How the `FolderSize` handler serves a path after live validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LiveLookup {
    /// Serve the indexed subtree of this FRN.
    Indexed(u64),
    /// The live directory is empty. `replaced` is the stale indexed FRN.
    Empty { frn: u64, replaced: Option<u64> },
    /// The path is not resolvable in the index: look up the live FRN.
    LiveFrn(LiveDirectory),
    Rejected {
        reason: &'static str,
        detail: Option<String>,
    },
}

pub(super) const ACCESS_DENIED: &str = "Access denied";

fn rejected(reason: &'static str) -> LiveLookup {
    LiveLookup::Rejected {
        reason,
        detail: None,
    }
}

pub(super) fn plan_lookup(
    indexed_frn: Option<u64>,
    serial: u32,
    live: Result<LiveDirectory, LiveCheckError>,
) -> LiveLookup {
    match (indexed_frn, live) {
        // A junction/symlink nobody may list: its content is counted at the
        // target, and the denial is permanent.
        (_, Ok(live)) if live.is_reparse && live.listing == Listing::Denied => {
            rejected(ACCESS_DENIED)
        }
        // FRNs are volume-local, even for empty and missing index records.
        (_, Ok(live)) if live.serial != serial => {
            rejected("Directory identity changed; index refresh pending")
        }
        (Some(indexed), Ok(live)) if indexed != live.frn => match live.listing {
            Listing::Empty => LiveLookup::Empty {
                frn: live.frn,
                replaced: Some(indexed),
            },
            _ => rejected("Directory identity changed; index refresh pending"),
        },
        // Matching FRN proves identity; a denied listing only skips the
        // empty-directory shortcut.
        (Some(indexed), Ok(live)) => match live.listing {
            Listing::Empty => LiveLookup::Empty {
                frn: indexed,
                replaced: None,
            },
            Listing::NonEmpty | Listing::Denied => LiveLookup::Indexed(indexed),
        },
        (None, Ok(live)) => LiveLookup::LiveFrn(live),
        (indexed, Err(error)) => LiveLookup::Rejected {
            reason: match (error.access_denied, indexed) {
                (true, _) => ACCESS_DENIED,
                (false, Some(_)) => "Live path validation failed",
                (false, None) => "Path not found in index",
            },
            detail: Some(error.message),
        },
    }
}

#[cfg(test)]
#[path = "live_directory_tests.rs"]
mod tests;
