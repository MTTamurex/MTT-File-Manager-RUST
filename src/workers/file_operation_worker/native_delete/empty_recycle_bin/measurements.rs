//! Opt-in timing of selected Recycle Bin removal against a bin inflated with
//! unselected synthetic entries. Only synthetic entries are removed.
use super::{reconciliation::Snapshot, selected_items};
use crate::infrastructure::copy_engine::CopyRuntime;
use crate::infrastructure::windows::recycle_bin::{self, entries::index_file, ComApartmentGuard};
use crate::workers::file_operation_worker::SendHwnd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::Foundation::HWND;

/// Unselected entries that every full enumeration has to walk.
const BACKGROUND: usize = 4000;
const SELECTED_FILES: usize = 300;
const FOLDER_FILES: usize = 2000;

fn create_files(root: &Path, count: usize) -> Vec<PathBuf> {
    (0..count)
        .map(|index| {
            let path = root.join(format!("synthetic-{index}.txt"));
            std::fs::write(&path, b"synthetic").unwrap();
            path
        })
        .collect()
}

fn recycle(paths: &[PathBuf]) {
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(paths.to_vec(), false);
    assert!(super::super::recycling::run(
        paths,
        HWND::default(),
        &job.operation,
        Arc::new(|_| {}),
        &|_, _, _| false,
        true,
    ));
}

/// Physical bin entries whose original path lies under `root`. Never panics:
/// it also runs while a failed measurement unwinds.
fn entries_from(root: &Path) -> Vec<PathBuf> {
    recycle_bin::enumerate_recycle_bin()
        .unwrap_or_default()
        .into_iter()
        .filter(|item| item.original_path.starts_with(root))
        .map(|item| item.physical_path)
        .collect()
}

/// Removes the synthetic entries recycled from `root` without Shell.
fn purge(root: &Path) -> usize {
    let entries = entries_from(root);
    for data in &entries {
        let _ = std::fs::remove_dir_all(data);
        let _ = std::fs::remove_file(data);
        if let Some(index) = index_file(data) {
            let _ = std::fs::remove_file(index);
        }
    }
    entries.len()
}

fn timed_removal(label: &str, selected_paths: &[PathBuf]) {
    let started = Instant::now();
    let selected = selected_items::select_items(selected_paths, || false).unwrap();
    let selection = started.elapsed();
    assert_eq!(selected.len(), selected_paths.len());

    let started = Instant::now();
    let enumerated = recycle_bin::enumerate_recycle_bin_shell_items(|| false).unwrap();
    let snapshot = Snapshot::capture(&enumerated);
    let enumeration = started.elapsed();
    let bin_entries = enumerated.len();
    drop((enumerated, snapshot));

    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(Vec::new(), true);
    let started = Instant::now();
    let outcome = selected_items::remove(&selected, SendHwnd(HWND::default()), &job.operation);
    let removal = started.elapsed();
    let removed = job
        .operation
        .deletion
        .as_ref()
        .unwrap()
        .removed
        .load(std::sync::atomic::Ordering::Relaxed);
    // Shell leaves the index files of permanently removed entries behind, and
    // the bin no longer lists such entries: remove them before any check can
    // fail. An entry whose data remains, or cannot be read, keeps its index
    // file for the purge.
    let index_left = selected_paths
        .iter()
        .filter(|data| {
            std::fs::symlink_metadata(data)
                .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        })
        .filter_map(|data| index_file(data))
        .filter(|index| std::fs::remove_file(index).is_ok())
        .count();
    assert!(selected_paths.iter().all(|data| !data.exists()));
    println!(
        "[bin-bench] case={label} bin_entries={bin_entries} selected={} \
         selection={selection:?} one_enumeration={enumeration:?} removal={removal:?} \
         removed={removed} outcome={:?} index_files_left={index_left}",
        selected_paths.len(),
        outcome.kind,
    );
}

/// A temporary folder named by its long path, the form the Recycle Bin
/// records: a short (8.3) `%TEMP%` would otherwise match no entry. Its bin
/// entries are purged when it goes out of scope, also after a failed check.
struct Synthetic {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Synthetic {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let canonical = std::fs::canonicalize(dir.path()).unwrap();
        let text = canonical.to_str().unwrap();
        let root = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text));
        Self { _dir: dir, root }
    }

    /// The entries recycled from this folder, which must number `expected`:
    /// finding none would measure nothing and leave them in the bin.
    fn recycled(&self, expected: usize) -> Vec<PathBuf> {
        let entries = entries_from(&self.root);
        assert_eq!(entries.len(), expected, "synthetic entries not found");
        entries
    }
}

impl Drop for Synthetic {
    fn drop(&mut self) {
        let purged = purge(&self.root);
        if purged > 0 {
            println!("[bin-bench] purged={purged}");
        }
    }
}

#[test]
#[ignore = "writes synthetic entries into the real Recycle Bin; run with --ignored --nocapture"]
fn selected_removal_in_a_large_bin() {
    let _com = ComApartmentGuard::init_sta_best_effort();
    let background = Synthetic::new();
    recycle(&create_files(&background.root, BACKGROUND));
    background.recycled(BACKGROUND);

    let files = Synthetic::new();
    recycle(&create_files(&files.root, SELECTED_FILES));
    timed_removal("files", &files.recycled(SELECTED_FILES));

    let folder = Synthetic::new();
    let tree = folder.root.join("synthetic-folder");
    std::fs::create_dir(&tree).unwrap();
    create_files(&tree, FOLDER_FILES);
    recycle(std::slice::from_ref(&tree));
    timed_removal("folder", &folder.recycled(1));

    assert_eq!(purge(&files.root) + purge(&folder.root), 0);
}
