//! Removes confirmed bin entries. This account's physical entries are removed
//! directly, several at a time: Shell spends milliseconds per entry on its own
//! bookkeeping. Shell handles other entries and rejected direct removals.
//! A deletion already accepted by Windows is never submitted a second time.
use super::{
    reconciliation::{exists, Snapshot},
    sink,
    tracking::Tracking,
};
use crate::infrastructure::windows::recycle_bin::{self, purge, RecycleBinShellItem};
use crate::workers::file_operation_worker::SendHwnd;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{IShellItem, SIGDN_NORMALDISPLAY};

/// Removals overlap their disk waits; measured on one volume, four workers
/// took about half the time of one for many small entries.
const WORKERS: usize = 4;
/// Names read between two cancellation checks.
const NAME_BATCH: usize = 256;

/// An entry to remove directly.
struct Direct<'a> {
    index: usize,
    data: &'a Path,
    /// The name the bin shows, for the progress display.
    name: Option<PathBuf>,
}

/// Returns the Shell phase's result, or `Ok(false)` when Shell had nothing to do.
pub(super) fn remove(
    items: &[RecycleBinShellItem],
    snapshot: &Snapshot,
    tracking: &Arc<Tracking>,
    hwnd: SendHwnd,
) -> windows::core::Result<bool> {
    let account = crate::infrastructure::windows::folder_access::process_user_sid();
    let mut plain_bins = HashMap::new();
    let (direct, mut shell) = partition(
        items.len(),
        account.as_deref(),
        |index| snapshot.data_entry(index),
        |bin| {
            plain_bins
                .entry(bin.to_path_buf())
                .or_insert_with(|| purge::PinnedBin::open(bin).ok())
                .is_some()
        },
    );
    let cancelled = || tracking.operation.progress.is_cancelled();
    // Names are read here: the Shell items belong to this thread's apartment.
    // A large bin takes a while, so a cancellation is honoured along the way.
    let mut named = Vec::with_capacity(direct.len());
    for (position, (index, data)) in direct.into_iter().enumerate() {
        if position % NAME_BATCH == 0 && cancelled() {
            return Ok(false);
        }
        named.push(Direct {
            index,
            data,
            name: display_name(&items[index].item).map(PathBuf::from),
        });
    }
    let direct = named;
    let progress = tracking.operation.deletion.as_ref().unwrap();
    shell.extend(remove_directly(&direct, tracking, &cancelled, |data| {
        let bin = data
            .parent()
            .and_then(|parent| plain_bins.get(parent))
            .and_then(Option::as_ref)
            .ok_or(std::io::ErrorKind::InvalidInput)?;
        bin.remove_entry(data, &cancelled, &progress.child_removed)
    }));
    drop(plain_bins);
    if shell.is_empty() || cancelled() {
        return Ok(false);
    }
    shell.sort_unstable();
    let remaining: Vec<_> = shell
        .iter()
        .map(|&index| RecycleBinShellItem {
            item: items[index].item.clone(),
        })
        .collect();
    let global = sink::global(tracking.clone());
    recycle_bin::delete_recycle_bin_items_with_progress(
        hwnd.0,
        &remaining,
        &global,
        |position, item| sink::item(tracking.clone(), shell[position], item),
        cancelled,
        || tracking.shell_started(),
    )
}

/// Indexes of entries to remove directly, with their data entries, and the
/// indexes left to Shell. Direct entries belong to `account` and lie in a bin
/// directory `plain_bin` accepts.
fn partition<'a>(
    count: usize,
    account: Option<&str>,
    data_entry: impl Fn(usize) -> Option<&'a Path>,
    mut plain_bin: impl FnMut(&Path) -> bool,
) -> (Vec<(usize, &'a Path)>, Vec<usize>) {
    let mut direct = Vec::new();
    let mut shell = Vec::new();
    for index in 0..count {
        let own = data_entry(index).filter(|data| {
            let Some(bin) = data.parent() else {
                return false;
            };
            let owner = bin.file_name();
            account.is_some_and(|account| {
                owner.is_some_and(|owner| owner.eq_ignore_ascii_case(account))
            }) && plain_bin(bin)
        });
        match own {
            Some(data) => direct.push((index, data)),
            None => shell.push(index),
        }
    }
    (direct, shell)
}

fn display_name(item: &IShellItem) -> Option<String> {
    // SAFETY: the returned string is owned by the caller and freed here.
    unsafe {
        let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let value = name.to_string().ok();
        CoTaskMemFree(Some(name.as_ptr().cast()));
        value.filter(|name| !name.is_empty())
    }
}

/// Only rejected removals whose data remains need Shell. After an accepted
/// deletion, the same name can already refer to a different file.
fn remove_directly(
    entries: &[Direct],
    tracking: &Tracking,
    cancelled: &(dyn Fn() -> bool + Sync),
    remove: impl Fn(&Path) -> std::io::Result<purge::Removal> + Sync,
) -> Vec<usize> {
    let progress = tracking.operation.deletion.as_ref().unwrap();
    let next = AtomicUsize::new(0);
    let left = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..WORKERS.min(entries.len()) {
            scope.spawn(|| loop {
                let position = next.fetch_add(1, Ordering::Relaxed);
                let Some(entry) = entries.get(position) else {
                    break;
                };
                if cancelled() {
                    continue;
                }
                progress.set_current(entry.name.as_deref());
                tracking.started(entry.index);
                match remove(entry.data) {
                    Ok(purge::Removal::Gone { index_handled }) => {
                        tracking.confirm_purge(entry.index, index_handled);
                    }
                    Ok(purge::Removal::Unconfirmed) => {}
                    Err(_) if exists(entry.data) == Some(false) => {
                        tracking.confirm_gone(entry.index)
                    }
                    Err(_) => left
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(entry.index),
                }
            });
        }
    });
    left.into_inner().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::copy_engine::CopyRuntime;

    const ACCOUNT: &str = "S-1-5-21-0-0-0-1001";

    fn entries(paths: &[PathBuf]) -> Vec<Direct<'_>> {
        paths
            .iter()
            .enumerate()
            .map(|(index, data)| Direct {
                index,
                data,
                name: None,
            })
            .collect()
    }

    #[test]
    fn only_this_accounts_entries_in_plain_bins_are_removed_directly() {
        let paths: Vec<Option<PathBuf>> = vec![
            Some(PathBuf::from(format!(
                r"C:\$Recycle.Bin\{ACCOUNT}\$RONE.txt"
            ))),
            None,
            Some(PathBuf::from(r"D:\$Recycle.Bin\s-1-5-21-0-0-0-1001\$RTWO")),
            Some(PathBuf::from(
                r"C:\$Recycle.Bin\S-1-5-21-0-0-0-1002\$ROTHER.txt",
            )),
            Some(PathBuf::from(format!(
                r"E:\$Recycle.Bin\{ACCOUNT}\$RLINKED.txt"
            ))),
        ];
        let entry = |index: usize| paths[index].as_deref();
        let mut checked = Vec::new();
        let (direct, shell) = partition(paths.len(), Some(ACCOUNT), entry, |bin| {
            checked.push(bin.to_path_buf());
            !bin.starts_with("E:\\")
        });
        let direct: Vec<_> = direct.iter().map(|(index, _)| *index).collect();
        assert_eq!((direct, shell), (vec![0, 2], vec![1, 3, 4]));
        // Only this account's bins are examined.
        assert_eq!(checked.len(), 3);
        let (direct, shell) = partition(paths.len(), None, entry, |_| true);
        assert!(direct.is_empty());
        assert_eq!(shell, [0, 1, 2, 3, 4]);
    }

    #[test]
    fn only_rejected_removals_with_remaining_data_go_to_shell() {
        let bin = tempfile::tempdir().unwrap();
        let paths: Vec<PathBuf> = (0..12)
            .map(|index| bin.path().join(format!("$R{index:02}")))
            .collect();
        for data in &paths {
            std::fs::write(data, b"data").unwrap();
        }
        let runtime = CopyRuntime::default();
        let job = runtime.start_delete(Vec::new(), true);
        let tracking = Tracking::new(job.operation.clone(), paths.len());
        // Multiples of three fail; 7 has a pending deletion;
        // 10 removes its data and then reports an error.
        let mut left = remove_directly(&entries(&paths), &tracking, &|| false, |data| {
            let name = data.file_name().unwrap().to_string_lossy();
            let number: usize = name[2..].parse().unwrap();
            if number.is_multiple_of(3) {
                Err(std::io::ErrorKind::PermissionDenied.into())
            } else if number == 7 {
                Ok(purge::Removal::Unconfirmed)
            } else if number == 10 {
                std::fs::remove_file(data)?;
                Err(std::io::ErrorKind::PermissionDenied.into())
            } else {
                std::fs::remove_file(data).map(|_| purge::Removal::Gone {
                    index_handled: true,
                })
            }
        });
        left.sort_unstable();
        assert_eq!(left, [0, 3, 6, 9]);
        let progress = job.operation.deletion.as_ref().unwrap();
        assert_eq!(progress.removed.load(Ordering::Relaxed), 7);
        assert_eq!(progress.failures.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_new_file_at_a_removed_name_is_never_queued_for_shell() {
        let dir = tempfile::tempdir().unwrap();
        let paths = [dir.path().join("$RSHARED.tmp")];
        std::fs::write(&paths[0], b"original").unwrap();
        let runtime = CopyRuntime::default();
        let job = runtime.start_delete(Vec::new(), true);
        let tracking = Tracking::new(job.operation.clone(), paths.len());
        let progress = job.operation.deletion.as_ref().unwrap();
        let left = remove_directly(&entries(&paths), &tracking, &|| false, |data| {
            let result = purge::remove_entry(data, &|| false, &progress.child_removed);
            // The progress observer may see the absence before the worker reports it.
            tracking.confirm_gone(0);
            std::fs::File::create_new(data).unwrap();
            result
        });
        assert!(left.is_empty());
        // A late observation of the replacement cannot undo the original removal.
        tracking.reconcile_item(0, true);
        assert!(tracking.index_handled(0));
        assert_eq!(progress.removed.load(Ordering::Relaxed), 1);
        assert_eq!(std::fs::read(&paths[0]).unwrap(), b"");
    }

    #[test]
    fn cancelling_inside_a_direct_folder_preserves_evidence_without_counting_the_root() {
        use crate::infrastructure::copy_engine::OutcomeKind;
        for directory in [false, true] {
            let bin = tempfile::tempdir().unwrap();
            let folder = bin.path().join("$RFOLDER");
            std::fs::create_dir(&folder).unwrap();
            let child = folder.join("child");
            if directory {
                std::fs::create_dir(&child).unwrap();
            } else {
                std::fs::write(&child, b"data").unwrap();
            }
            let runtime = CopyRuntime::default();
            let job = runtime.start_delete(Vec::new(), true);
            let tracking = Tracking::new(job.operation.clone(), 1);
            let progress = job.operation.deletion.as_ref().unwrap();
            let cancelled = || {
                if !child.exists() {
                    job.operation.progress.cancel();
                }
                job.operation.progress.is_cancelled()
            };
            let roots = [folder];
            let left = remove_directly(&entries(&roots), &tracking, &cancelled, |data| {
                purge::remove_entry(data, &cancelled, &progress.child_removed)
            });
            assert_eq!(left, [0]);
            assert!(roots[0].exists() && !child.exists());
            assert_eq!(tracking.outcome(Ok(false)).kind, OutcomeKind::Cancelled);
            assert!(progress.child_removed.load(Ordering::Relaxed));
            assert_eq!(progress.unconfirmed.load(Ordering::Relaxed), 1);
            assert_eq!(progress.removed.load(Ordering::Relaxed), 0);
            assert_eq!(progress.failures.load(Ordering::Relaxed), 0);
        }
    }

    #[test]
    fn cancellation_leaves_unstarted_entries_for_nobody() {
        let paths: Vec<PathBuf> = (0..8).map(|_| PathBuf::from(r"C:\missing")).collect();
        let runtime = CopyRuntime::default();
        let job = runtime.start_delete(Vec::new(), true);
        let tracking = Tracking::new(job.operation.clone(), paths.len());
        let left = remove_directly(&entries(&paths), &tracking, &|| true, |_| {
            panic!("removed after cancel")
        });
        assert!(left.is_empty());
    }
}
