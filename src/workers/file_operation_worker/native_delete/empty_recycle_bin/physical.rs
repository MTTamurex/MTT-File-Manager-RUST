//! Selected bin entries addressed through their own files, so a selection
//! costs only its size instead of an enumeration of the whole bin.
//!
//! An item parsed from an entry's data path is a filesystem item, not a
//! Recycle Bin namespace item; Shell removes it permanently all the same and
//! then no longer lists the entry. The bin change is notified afterwards.
use crate::infrastructure::windows::recycle_bin::entries;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

mod items;
pub(super) use items::ShellItems;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Selection<T> {
    Items(Vec<T>),
    /// A requested entry is not in the bin: nothing may be removed.
    Blocked,
    /// A request names something other than this account's physical entries.
    NotPhysical,
}

/// What the bin holds for one entry.
pub(super) struct EntryFiles {
    pub(super) data: bool,
    pub(super) index: bool,
}

/// Every request must be a data entry (`X:\$Recycle.Bin\<account>\$R…`) of
/// `account` whose data and index files both exist; duplicates collapse.
pub(super) fn select<T>(
    paths: &[PathBuf],
    account: &str,
    probe: impl Fn(&Path) -> EntryFiles,
    mut create: impl FnMut(&Path) -> windows::core::Result<T>,
) -> windows::core::Result<Selection<T>> {
    let mut entries = Vec::with_capacity(paths.len());
    let mut seen = HashSet::with_capacity(paths.len());
    for path in paths {
        let Some(data) = path.to_str().and_then(entries::data_entry) else {
            return Ok(Selection::NotPhysical);
        };
        let owner = data.parent().and_then(Path::file_name);
        if !owner.is_some_and(|owner| owner.eq_ignore_ascii_case(account)) {
            return Ok(Selection::NotPhysical);
        }
        let data = shell_path(data);
        if seen.insert(data.to_string_lossy().to_lowercase()) {
            entries.push(data);
        }
    }
    if entries.is_empty() {
        return Ok(Selection::NotPhysical);
    }
    if !entries.iter().all(|data| {
        let files = probe(data);
        files.data && files.index
    }) {
        return Ok(Selection::Blocked);
    }
    let items = entries
        .iter()
        .map(|data| create(data))
        .collect::<windows::core::Result<_>>()?;
    Ok(Selection::Items(items))
}

/// The entry's files as they are on disk. The data entry is never followed:
/// a link recycled as such is the entry itself.
pub(super) fn entry_files(data: &Path) -> EntryFiles {
    EntryFiles {
        data: std::fs::symlink_metadata(data).is_ok(),
        index: entries::index_file(data)
            .and_then(|index| std::fs::symlink_metadata(index).ok())
            .is_some_and(|metadata| metadata.is_file()),
    }
}

/// Shell parses drive paths, not verbatim ones.
fn shell_path(data: &Path) -> PathBuf {
    let text = data.to_string_lossy();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

#[cfg(test)]
mod tests;
