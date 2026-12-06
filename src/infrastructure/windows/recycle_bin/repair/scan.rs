//! Reads this account's bin directories and compares them with Shell's
//! listing. The directories are read first: an item recycled afterwards is
//! not a candidate, and one listed by Shell is never reported as hidden.
use super::{key, shell_listed, HiddenEntry, Listing, ScanReport, MIN_RECORD_AGE};
use crate::infrastructure::windows::recycle_bin::bins::{bin_directories, CriticalErrorsSilenced};
use crate::infrastructure::windows::recycle_bin::{entries, ComApartmentGuard};
use std::collections::HashSet;
use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

/// One entry of a bin directory.
#[derive(Clone, Debug)]
pub(super) struct Listed {
    pub(super) path: PathBuf,
    pub(super) is_dir: bool,
    pub(super) is_reparse: bool,
    pub(super) len: u64,
    pub(super) modified: Option<SystemTime>,
}

#[derive(Debug, Default)]
pub(super) struct Classified {
    pub(super) orphan_records: Vec<PathBuf>,
    /// Hidden data entries with their unaccepted index record, if any.
    pub(super) hidden: Vec<(Listed, Option<PathBuf>)>,
}

/// Scans, removes index records without data and reports hidden data.
pub(crate) fn scan(cancelled: &dyn Fn() -> bool) -> io::Result<ScanReport> {
    let _com = ComApartmentGuard::init_sta_best_effort();
    let _silenced = CriticalErrorsSilenced::new();
    let account = crate::infrastructure::windows::folder_access::process_user_sid()
        .ok_or_else(|| io::Error::other("account unavailable"))?;
    let bins = bin_directories(&account);
    let mut found = Vec::new();
    let mut unreadable_bins = 0;
    for bin in &bins {
        // A partial listing could pair entries wrongly: a bin is read whole
        // or skipped.
        match read_bin(bin) {
            Ok(entries) => found.extend(entries),
            Err(_) => unreadable_bins += 1,
        }
        check(cancelled)?;
    }
    let listed = shell_listed(cancelled)?;
    let classified = classify(found, &listed, SystemTime::now());
    let orphan_records_removed = super::actions::remove_orphan_records(&classified.orphan_records);
    let mut hidden = Vec::with_capacity(classified.hidden.len());
    for (entry, index) in classified.hidden {
        check(cancelled)?;
        hidden.push(hidden_entry(entry, index, cancelled)?);
    }
    Ok(ScanReport {
        hidden,
        orphan_records_removed,
        bins: bins.len() - unreadable_bins,
        unreadable_bins,
    })
}

pub(super) fn read_bin(bin: &Path) -> io::Result<Vec<Listed>> {
    let mut listed = Vec::new();
    for entry in std::fs::read_dir(bin)? {
        let entry = entry?;
        let metadata = entry.metadata()?;
        listed.push(Listed {
            path: entry.path(),
            is_dir: metadata.is_dir(),
            is_reparse: metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0,
            len: metadata.len(),
            modified: metadata.modified().ok(),
        });
    }
    Ok(listed)
}

/// Index records whose data entry is absent and that are old enough, and
/// data entries Shell certainly does not list.
pub(super) fn classify(found: Vec<Listed>, listing: &Listing, now: SystemTime) -> Classified {
    let data: HashSet<String> = found
        .iter()
        .filter(|entry| entries::display_name(&entry.path).is_some())
        .map(|entry| key(&entry.path))
        .collect();
    let records: HashSet<String> = found
        .iter()
        .filter(|entry| !entry.is_dir && entries::data_file(&entry.path).is_some())
        .map(|entry| key(&entry.path))
        .collect();
    let mut classified = Classified::default();
    for entry in found {
        if let Some(data_file) = entries::data_file(&entry.path) {
            let old_enough = entry
                .modified
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age >= MIN_RECORD_AGE);
            if !entry.is_dir && old_enough && !data.contains(&key(&data_file)) {
                classified.orphan_records.push(entry.path);
            }
        } else if let Some(index) = entries::index_file(&entry.path) {
            let index = records.contains(&key(&index)).then_some(index);
            if listing.hides(&entry.path, index.is_some()) {
                classified.hidden.push((entry, index));
            }
        }
    }
    classified
}

fn hidden_entry(
    entry: Listed,
    index: Option<PathBuf>,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<HiddenEntry> {
    let size = if entry.is_dir && !entry.is_reparse {
        folder_size(&entry.path, cancelled)?
    } else {
        entry.len
    };
    Ok(HiddenEntry {
        name: entries::display_name(&entry.path)
            .unwrap_or_default()
            .to_string(),
        data: entry.path,
        index,
        is_dir: entry.is_dir,
        size,
        modified_unix: entry
            .modified
            .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |age| age.as_secs()),
    })
}

/// Bytes of the files inside a folder; links are counted, never followed.
/// Unreadable parts are skipped: the size is informative only.
fn folder_size(folder: &Path, cancelled: &dyn Fn() -> bool) -> io::Result<u64> {
    let mut total = 0u64;
    let mut pending = vec![folder.to_path_buf()];
    while let Some(directory) = pending.pop() {
        check(cancelled)?;
        let Ok(listing) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in listing.flatten() {
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let reparse = metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0;
            if metadata.is_dir() && !reparse {
                pending.push(entry.path());
            } else {
                total = total.saturating_add(metadata.len());
            }
        }
    }
    Ok(total)
}

fn check(cancelled: &dyn Fn() -> bool) -> io::Result<()> {
    if cancelled() {
        Err(io::ErrorKind::Interrupted.into())
    } else {
        Ok(())
    }
}
