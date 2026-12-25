//! Live (on-disk) validation of a directory before serving its indexed size.
//!
//! Windows compatibility junctions on the system drive deny *List folder* to
//! every account, including LocalSystem. A denied listing is permanent, so it
//! is reported as such instead of a transient failure the client would retry.

use windows::Win32::Storage::FileSystem::FILE_LIST_DIRECTORY;

use super::directory_listing;
use crate::access_scope::{DirectoryIdentity, IndexedVolume};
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

fn open_error(error: std::io::Error) -> LiveCheckError {
    LiveCheckError {
        access_denied: error.kind() == std::io::ErrorKind::PermissionDenied,
        message: format!("Directory open failed: {error}"),
    }
}

fn listing_from_io(result: std::io::Result<bool>) -> Result<Listing, LiveCheckError> {
    match result {
        Ok(true) => Ok(Listing::Empty),
        Ok(false) => Ok(Listing::NonEmpty),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Ok(Listing::Denied),
        Err(error) => Err(LiveCheckError::other(error.to_string())),
    }
}

pub(super) fn inspect(volume: &IndexedVolume, path: &str) -> Result<LiveDirectory, LiveCheckError> {
    // Open on the indexed volume in either context. Identity and emptiness
    // must describe one object, even if the name is reused during inspection.
    let (file, listable) = match volume.open_path(path, FILE_LIST_DIRECTORY.0) {
        Ok(file) => (file, true),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            // Retain the identity-only fallback for protected directories.
            (volume.open_path(path, 0).map_err(open_error)?, false)
        }
        Err(error) => return Err(open_error(error)),
    };
    let (identity, is_reparse) = DirectoryIdentity::inspect(&file)
        .ok_or_else(|| LiveCheckError::other("Directory identity unavailable"))?;
    let listing = if !listable {
        Listing::Denied
    } else if is_reparse {
        // A junction's target is counted at its own location. Never follow
        // it as the service to decide the contents of the link.
        Listing::Empty
    } else {
        listing_from_io(directory_listing::is_empty(&file))?
    };
    Ok(LiveDirectory {
        frn: identity.file_id & FRN_MASK,
        serial: identity.serial,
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
