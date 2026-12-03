//! Name search through a folder and its subfolders by enumerating them.
//!
//! The fallback for folder searches the search service cannot answer: network
//! shares, volumes it does not index, and an older or stopped service.

use std::path::{Path, PathBuf};

use mtt_search_protocol::name_query::NameQuery;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    FILE_ATTRIBUTE_DIRECTORY, FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
};

use crate::domain::file_entry::FileEntry;
use crate::infrastructure::onedrive;
use crate::infrastructure::windows::directory_entry_filter::should_include_directory_entry;
use crate::infrastructure::windows::folder_size::is_junction_or_symlink;
use crate::infrastructure::windows::hdd_directory_reader::{create_file_entry, extract_filename};

/// Matches handed to `emit` at a time.
const EMIT_BATCH: usize = 256;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WalkEnd {
    Complete,
    /// `limit` matches were found; the rest of the folder was not searched.
    Truncated,
    Cancelled,
}

/// Emits every item below `root` whose name matches `query`, in batches.
/// Junctions and symbolic links are listed but not entered, so a link cannot
/// lead the walk out of `root` or around in a cycle. Folders that cannot be
/// opened are skipped.
pub(crate) fn walk_subtree(
    root: &Path,
    query: &NameQuery,
    show_hidden: bool,
    limit: usize,
    is_cancelled: impl Fn() -> bool,
    mut emit: impl FnMut(Vec<FileEntry>),
) -> WalkEnd {
    let is_onedrive = onedrive::is_cloud_sync_path(root);
    let mut pending = vec![root.to_path_buf()];
    let mut batch = Vec::new();
    let mut found = 0usize;
    let mut end = WalkEnd::Complete;

    'walk: while let Some(folder) = pending.pop() {
        if is_cancelled() {
            end = WalkEnd::Cancelled;
            break;
        }
        for (entry, descend) in list_folder(&folder, is_onedrive, show_hidden) {
            if let Some(child) = descend {
                pending.push(child);
            }
            if !query.matches(&entry.name) {
                continue;
            }
            batch.push(entry);
            found += 1;
            if batch.len() == EMIT_BATCH {
                emit(std::mem::take(&mut batch));
            }
            if found >= limit {
                end = WalkEnd::Truncated;
                break 'walk;
            }
        }
    }
    if !batch.is_empty() && end != WalkEnd::Cancelled {
        emit(batch);
    }
    end
}

/// The visible items of `folder`, each with the path to enter when it is a
/// real subfolder.
fn list_folder(
    folder: &Path,
    is_onedrive: bool,
    show_hidden: bool,
) -> Vec<(FileEntry, Option<PathBuf>)> {
    let wide: Vec<u16> = folder
        .join("*")
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut data = WIN32_FIND_DATAW::default();
    let Ok(handle) = (unsafe {
        FindFirstFileExW(
            PCWSTR(wide.as_ptr()),
            FindExInfoBasic,
            &mut data as *mut _ as *mut std::ffi::c_void,
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    }) else {
        return Vec::new();
    };

    let mut items = Vec::new();
    loop {
        if let Ok(name) = extract_filename(&data.cFileName) {
            let attributes = data.dwFileAttributes;
            if name != "."
                && name != ".."
                && should_include_directory_entry(&name, attributes, show_hidden)
            {
                if let Ok(entry) = create_file_entry(&data, folder, &name, is_onedrive) {
                    let real_folder = (attributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0
                        && !is_junction_or_symlink(attributes, data.dwReserved0);
                    let descend = real_folder.then(|| entry.path.clone());
                    items.push((entry, descend));
                }
            }
        }
        if unsafe { FindNextFileW(handle, &mut data) }.is_err() {
            break;
        }
    }
    unsafe {
        let _ = FindClose(handle);
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sample_tree() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("a").join("deep")).unwrap();
        fs::write(root.path().join("report.txt"), b"x").unwrap();
        fs::write(root.path().join("a").join("notes.txt"), b"x").unwrap();
        fs::write(
            root.path().join("a").join("deep").join("report-final.txt"),
            b"x",
        )
        .unwrap();
        fs::write(root.path().join("a").join("image.png"), b"x").unwrap();
        root
    }

    fn names(root: &Path, query: &str, limit: usize) -> (Vec<String>, WalkEnd) {
        let mut found = Vec::new();
        let end = walk_subtree(
            root,
            &NameQuery::new(query),
            true,
            limit,
            || false,
            |batch| found.extend(batch.into_iter().map(|entry| entry.name)),
        );
        found.sort();
        (found, end)
    }

    #[test]
    fn finds_matches_in_nested_folders() {
        let root = sample_tree();
        let (found, end) = names(root.path(), "report", 100);
        assert_eq!(found, ["report-final.txt", "report.txt"]);
        assert_eq!(end, WalkEnd::Complete);
    }

    #[test]
    fn uses_the_local_filter_wildcards_and_alternatives() {
        let root = sample_tree();
        let (found, _) = names(root.path(), "*.png;notes*", 100);
        assert_eq!(found, ["image.png", "notes.txt"]);
        let (found, _) = names(root.path(), "deep", 100);
        assert_eq!(found, ["deep"]);
    }

    #[test]
    fn stops_at_the_limit() {
        let root = sample_tree();
        let (found, end) = names(root.path(), ".txt", 2);
        assert_eq!(found.len(), 2);
        assert_eq!(end, WalkEnd::Truncated);
    }

    #[test]
    fn cancellation_emits_nothing_more() {
        let root = sample_tree();
        let mut emitted = 0;
        let end = walk_subtree(
            root.path(),
            &NameQuery::new(".txt"),
            true,
            100,
            || true,
            |_| emitted += 1,
        );
        assert_eq!(end, WalkEnd::Cancelled);
        assert_eq!(emitted, 0);
    }
}
