//! Repairs found by a scan. Every entry is checked again first: it must
//! still exist and still be absent from a fresh Shell listing.
use super::{shell_listed, shell_ops, HiddenEntry, Listing, MIN_RECORD_AGE};
use crate::infrastructure::windows::recycle_bin::{entries, ComApartmentGuard};
use std::io;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::E_ABORT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Skip {
    /// The bin lists it again, or it is gone.
    NoLongerHidden,
    Failed,
    Cancelled,
}

/// An entry an action left alone, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Skipped {
    pub(crate) data: PathBuf,
    pub(crate) name: String,
    pub(crate) reason: Skip,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ActionReport {
    pub(crate) completed: usize,
    pub(crate) skipped: Vec<Skipped>,
}

/// Moves hidden data entries into `destination` under their readable names;
/// Shell renames on collision.
pub(crate) fn recover(
    hidden: &[HiddenEntry],
    destination: &Path,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<ActionReport> {
    if destination
        .components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    with_listing(cancelled, |listed| {
        apply(hidden, listed, cancelled, |entry| {
            shell_ops::move_item(&entry.data, destination, &entry.name)
        })
    })
}

/// Permanently deletes hidden data entries.
pub(crate) fn delete(
    hidden: &[HiddenEntry],
    cancelled: &dyn Fn() -> bool,
) -> io::Result<ActionReport> {
    with_listing(cancelled, |listed| {
        apply(hidden, listed, cancelled, |entry| {
            shell_ops::delete_item(&entry.data)
        })
    })
}

fn with_listing(
    cancelled: &dyn Fn() -> bool,
    action: impl FnOnce(&Listing) -> ActionReport,
) -> io::Result<ActionReport> {
    let _com = ComApartmentGuard::init_sta_best_effort();
    let listed = shell_listed(cancelled)?;
    Ok(action(&listed))
}

/// Applies `operation` to every entry that is still hidden. A completed
/// entry's data must be gone afterwards; its unaccepted index record is then
/// removed too.
pub(super) fn apply(
    hidden: &[HiddenEntry],
    listing: &Listing,
    cancelled: &dyn Fn() -> bool,
    mut operation: impl FnMut(&HiddenEntry) -> windows::core::Result<()>,
) -> ActionReport {
    let mut report = ActionReport::default();
    for entry in hidden {
        let skip = if cancelled() {
            Some(Skip::Cancelled)
        } else if !still_hidden(entry, listing) {
            Some(Skip::NoLongerHidden)
        } else {
            // The disk decides: Shell may report a denial it overcame through
            // its elevation prompt, or success while the data remains.
            let result = operation(entry);
            if is_gone(&entry.data) {
                None
            } else if result.is_err_and(|error| error.code() == E_ABORT) {
                Some(Skip::Cancelled)
            } else {
                Some(Skip::Failed)
            }
        };
        match skip {
            Some(reason) => report.skipped.push(Skipped {
                data: entry.data.clone(),
                name: entry.name.clone(),
                reason,
            }),
            None => {
                if let Some(index) = &entry.index {
                    let _ = remove_record(index);
                }
                report.completed += 1;
            }
        }
    }
    report
}

/// Removes index records whose data entry is still absent and that are still
/// old enough; returns how many were removed.
pub(super) fn remove_orphan_records(records: &[PathBuf]) -> usize {
    records
        .iter()
        .filter(|record| {
            entries::data_file(record).is_some_and(|data| is_gone(&data))
                && std::fs::symlink_metadata(record)
                    .ok()
                    .and_then(|metadata| metadata.modified().ok())
                    .and_then(|modified| modified.elapsed().ok())
                    .is_some_and(|age| age >= MIN_RECORD_AGE)
                && remove_record(record).is_ok()
        })
        .count()
}

/// Only a regular file in place of an index record is removed.
fn remove_record(record: &Path) -> io::Result<()> {
    if std::fs::symlink_metadata(record)?.is_file() {
        std::fs::remove_file(record)
    } else {
        Err(io::ErrorKind::InvalidInput.into())
    }
}

/// The data is still there, no index record appeared since the scan, and
/// the bin still does not list it.
fn still_hidden(entry: &HiddenEntry, listing: &Listing) -> bool {
    let index_appeared = entry.index.is_none()
        && entries::index_file(&entry.data).is_some_and(|index| exists(&index));
    exists(&entry.data) && !index_appeared && listing.hides(&entry.data, entry.index.is_some())
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// Absent for certain: an unreadable entry is not gone.
fn is_gone(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}
