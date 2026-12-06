//! Finds and repairs what a bin holds but does not list for this account:
//! index records whose data is gone, and data the bin no longer shows (no
//! index record, or one Shell does not accept). The latter cannot be restored
//! or removed through the Recycle Bin at all.
//!
//! Only this account's bin directories are read, and every action re-checks
//! an entry against a fresh Shell listing before touching it.
mod actions;
mod scan;
mod shell_ops;

#[cfg(test)]
pub(crate) use actions::Skipped;
pub(crate) use actions::{delete, recover, ActionReport, Skip};
pub(crate) use scan::scan;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{IShellItem, SIGDN_DESKTOPABSOLUTEPARSING};

/// A data entry the bin does not list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HiddenEntry {
    /// `X:\$Recycle.Bin\<account>\$R…`
    pub(crate) data: PathBuf,
    /// Its index record when one exists that Shell does not accept.
    pub(crate) index: Option<PathBuf>,
    /// The entry name without its prefix; the original name is unknown.
    pub(crate) name: String,
    pub(crate) is_dir: bool,
    /// Bytes of the file or of the files inside the folder.
    pub(crate) size: u64,
    pub(crate) modified_unix: u64,
}

#[derive(Debug, Default)]
pub(crate) struct ScanReport {
    pub(crate) hidden: Vec<HiddenEntry>,
    /// Index records without data, removed during the scan.
    pub(crate) orphan_records_removed: usize,
    /// This account's bin directories that were read.
    pub(crate) bins: usize,
    /// Bin directories that could not be read and were skipped whole.
    pub(crate) unreadable_bins: usize,
}

/// Index records younger than this may belong to an item being recycled
/// right now (the record is written before the data moves in).
const MIN_RECORD_AGE: std::time::Duration = std::time::Duration::from_secs(60);

/// How Shell's parsing names and bin paths are compared.
fn key(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_lowercase()
}

/// What Shell lists right now.
#[derive(Debug, Default)]
struct Listing {
    /// Listed data entries, by `key`.
    names: HashSet<String>,
    /// Every listed item was named by its data entry. Otherwise an entry
    /// missing from `names` may still be listed under another name.
    complete: bool,
}

impl Listing {
    /// Whether the bin certainly does not list `data`. A listed entry never
    /// is hidden (Shell may have written its index record after the bin was
    /// read). Otherwise an entry without an index record is hidden, since
    /// Shell never lists one; an entry with a record only when the listing
    /// names every entry by its data entry.
    fn hides(&self, data: &Path, has_index: bool) -> bool {
        !self.names.contains(&key(data)) && (!has_index || self.complete)
    }
}

/// Needs an apartment.
fn shell_listed(cancelled: &dyn Fn() -> bool) -> std::io::Result<Listing> {
    let items = super::enumerate_recycle_bin_shell_items(cancelled)?;
    let mut listing = Listing {
        complete: true,
        ..Listing::default()
    };
    for item in &items {
        match parsing_name(&item.item).filter(|name| super::entries::data_entry(name).is_some()) {
            Some(name) => {
                listing.names.insert(key(Path::new(&name)));
            }
            None => listing.complete = false,
        }
    }
    Ok(listing)
}

fn parsing_name(item: &IShellItem) -> Option<String> {
    // SAFETY: the returned string is owned by the caller and freed here.
    unsafe {
        let name = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok()?;
        let value = name.to_string().ok();
        CoTaskMemFree(Some(name.as_ptr().cast()));
        value.filter(|name| !name.is_empty())
    }
}

#[cfg(test)]
mod tests;
