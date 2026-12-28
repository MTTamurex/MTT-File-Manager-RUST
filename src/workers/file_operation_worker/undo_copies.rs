//! Records which copies can be undone, and sends them to the Recycle Bin on undo.

use super::{sanitize_operation_path, FileOperationResult, SendHwnd};
use crate::domain::undo::{CopiedItem, UndoEntry};
use crate::infrastructure::windows::shell_operations::{
    comparable_path, item_identity, recycle_single_item, RecycleSingleError, ShellTransferOutcome,
};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, SystemTime};

/// File systems store times coarsely and may round them up: FAT keeps write
/// times in 2-second steps and exFAT keeps creation times in 10 ms steps, so
/// a copy's own times can read later than when the copy finished.
const TIME_PRECISION: Duration = Duration::from_secs(2);

/// Records a finished copy of `created` top-level items plus `untracked`
/// other items it copied without reporting where. Only items created at a
/// path that was free can be undone; the entry is recorded even when none
/// can, so Ctrl+Z never silently undoes an older operation instead.
/// The worker captures `finished_at` before processing the copy results.
pub(super) fn record_copies(
    created: Vec<PathBuf>,
    untracked: usize,
    occupied: &HashSet<String>,
    finished_at: SystemTime,
    sender: &Sender<FileOperationResult>,
) {
    if created.is_empty() && untracked == 0 {
        return;
    }
    let changed = created.len() + untracked;
    let items: Vec<CopiedItem> = created
        .into_iter()
        .filter(|path| !occupied.contains(&comparable_path(path)))
        .filter_map(|path| {
            let identity = item_identity(&path).ok()?;
            Some(CopiedItem { path, identity })
        })
        .collect();
    let left_behind = changed - items.len();
    let _ = sender.send(FileOperationResult::UndoRecorded(UndoEntry::Copy {
        items,
        left_behind,
        finished_at,
    }));
}

/// A copy that ran without reporting its items still changed something when
/// it finished or created any of its free destinations: all `requested` items
/// then count as copied without a known path.
pub(super) fn untracked_copies(
    outcome: &ShellTransferOutcome,
    requested: usize,
    copied_dests: &[PathBuf],
) -> usize {
    let copied = outcome.succeeded
        || copied_dests
            .iter()
            .any(|dest| std::fs::symlink_metadata(dest).is_ok());
    if outcome.tracked || !copied {
        0
    } else {
        requested
    }
}

/// Whether nothing in the tree at `path` was created or written after
/// `finished_at`, give or take the file system's time precision. A folder's
/// own write time changes when an entry is added, removed or renamed in it.
/// Links are checked themselves, never followed.
fn unchanged_since(path: &Path, finished_at: SystemTime) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return false;
    };
    let latest = finished_at + TIME_PRECISION;
    let later = |time: std::io::Result<SystemTime>| time.map_or(true, |time| time > latest);
    if later(metadata.modified()) || later(metadata.created()) {
        return false;
    }
    if !metadata.is_dir() {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return false;
    };
    entries
        .into_iter()
        .all(|entry| entry.is_ok_and(|entry| unchanged_since(&entry.path(), finished_at)))
}

enum Skipped {
    Changed,
    NotRecyclable,
    Failed,
}

/// Returns the validated path, in the form the views list it.
fn recycle_copy(
    item: &CopiedItem,
    finished_at: SystemTime,
    hwnd: &SendHwnd,
) -> Result<PathBuf, Skipped> {
    let path = sanitize_operation_path(&item.path).map_err(|_| Skipped::Failed)?;
    if item_identity(&path).ok() != Some(item.identity) {
        return Err(Skipped::Failed);
    }
    if !unchanged_since(&path, finished_at) {
        return Err(Skipped::Changed);
    }
    recycle_single_item(&path, hwnd.0).map_err(|error| match error {
        RecycleSingleError::NotRecyclable => Skipped::NotRecyclable,
        RecycleSingleError::Failed(_) => Skipped::Failed,
    })?;
    Ok(path)
}

/// Sends unchanged copies to the Recycle Bin, never deleting anything for
/// good, and reports them as deleted so views and caches follow.
pub(super) fn handle_undo_copy(
    items: Vec<CopiedItem>,
    finished_at: SystemTime,
    hwnd: SendHwnd,
    sender: &Sender<FileOperationResult>,
) {
    let mut recycled: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    let (mut changed, mut not_recyclable, mut failed) = (0, 0, 0);
    for item in &items {
        match recycle_copy(item, finished_at, &hwnd) {
            Ok(path) => {
                if let Some(folder) = path.parent() {
                    recycled.entry(folder.to_path_buf()).or_default().push(path);
                }
            }
            Err(Skipped::Changed) => changed += 1,
            Err(Skipped::NotRecyclable) => not_recyclable += 1,
            Err(Skipped::Failed) => failed += 1,
        }
    }

    let count: usize = recycled.values().map(Vec::len).sum();
    if count > 0 {
        let _ = sender.send(FileOperationResult::DeleteCompleted {
            parent_folders: recycled.keys().cloned().collect(),
            deleted_paths: recycled.into_values().flatten().collect(),
        });
        let _ = sender.send(FileOperationResult::RecycleBinChanged);
        let _ = sender.send(FileOperationResult::UndoCopyCompleted { count });
    }
    for (count, key) in [
        (changed, "undo.copy_changed"),
        (not_recyclable, "undo.copy_not_recyclable"),
        (failed, "undo.copy_failed"),
    ] {
        if count > 0 {
            let _ = sender.send(FileOperationResult::OperationFailed {
                message: rust_i18n::t!(key, count = count).to_string(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    fn events(run: impl FnOnce(&Sender<FileOperationResult>)) -> Vec<FileOperationResult> {
        let (sender, receiver) = std::sync::mpsc::channel();
        run(&sender);
        receiver.try_iter().collect()
    }

    fn copy_entry(events: &[FileOperationResult]) -> (Vec<CopiedItem>, usize, SystemTime) {
        match events {
            [FileOperationResult::UndoRecorded(UndoEntry::Copy {
                items,
                left_behind,
                finished_at,
            })] => (items.clone(), *left_behind, *finished_at),
            _ => panic!("one copy entry expected"),
        }
    }

    #[test]
    fn a_copy_onto_an_existing_path_is_recorded_but_left_alone() {
        let root = tempfile::tempdir().unwrap();
        let new = root.path().join("new.txt");
        let replaced = root.path().join("replaced.txt");
        std::fs::write(&replaced, b"before").unwrap();
        let occupied = HashSet::from([comparable_path(&replaced)]);
        std::fs::write(&new, b"copy").unwrap();
        std::fs::write(&replaced, b"copy").unwrap();

        let created = vec![new.clone(), replaced];
        let events = events(|sender| record_copies(created, 0, &occupied, UNIX_EPOCH, sender));

        let (items, left_behind, _) = copy_entry(&events);
        assert_eq!(
            items.iter().map(|item| &item.path).collect::<Vec<_>>(),
            [&new]
        );
        assert_eq!(left_behind, 1);
    }

    #[test]
    fn an_unreported_copy_counts_its_items_only_when_it_changed_something() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("file.txt");
        let unreported = |succeeded| ShellTransferOutcome {
            succeeded,
            ..ShellTransferOutcome::default()
        };
        let dests = std::slice::from_ref(&dest);

        assert_eq!(untracked_copies(&unreported(true), 2, dests), 2);
        assert_eq!(untracked_copies(&unreported(false), 2, dests), 0);
        std::fs::write(&dest, b"copy").unwrap();
        assert_eq!(untracked_copies(&unreported(false), 2, dests), 2);
        let reported = ShellTransferOutcome {
            succeeded: true,
            tracked: true,
            ..ShellTransferOutcome::default()
        };
        assert_eq!(untracked_copies(&reported, 2, dests), 0);
    }

    #[test]
    fn undo_records_the_exact_copy_completion_time_from_the_worker() {
        let finished_at = UNIX_EPOCH + Duration::from_nanos(123_456_700);
        let events =
            events(|sender| record_copies(Vec::new(), 2, &HashSet::new(), finished_at, sender));
        let (items, left_behind, recorded_at) = copy_entry(&events);
        assert!(items.is_empty());
        assert_eq!(left_behind, 2);
        assert_eq!(recorded_at, finished_at);
    }

    #[test]
    fn a_copy_that_created_nothing_is_not_recorded() {
        let events =
            events(|sender| record_copies(Vec::new(), 0, &HashSet::new(), UNIX_EPOCH, sender));
        assert!(events.is_empty());
    }

    /// Writes `path` as if `after` the copy finished: tests cannot wait out
    /// the time precision, so the change's time is set directly.
    fn write_later(path: &Path, finished_at: SystemTime, after: Duration) {
        use std::os::windows::fs::FileTimesExt;
        let file = std::fs::File::create(path).unwrap();
        let time = finished_at + after;
        file.set_times(
            std::fs::FileTimes::new()
                .set_modified(time)
                .set_created(time),
        )
        .unwrap();
    }

    #[test]
    fn a_copy_stays_unchanged_until_something_inside_it_is_written() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("folder");
        let file = folder.join("inner").join("file.txt");
        std::fs::create_dir_all(folder.join("inner")).unwrap();
        std::fs::write(&file, b"1").unwrap();
        let finished_at = SystemTime::now();
        assert!(unchanged_since(&folder, finished_at));

        write_later(&file, finished_at, Duration::from_secs(3));

        assert!(!unchanged_since(&folder, finished_at));
    }

    #[test]
    fn a_file_added_inside_a_copy_counts_as_a_change() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("folder");
        std::fs::create_dir_all(folder.join("inner")).unwrap();
        let finished_at = SystemTime::now();

        write_later(
            &folder.join("inner").join("added.txt"),
            finished_at,
            Duration::from_secs(3),
        );

        assert!(!unchanged_since(&folder, finished_at));
    }

    #[test]
    fn times_rounded_up_by_the_file_system_are_not_a_change() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("file.txt");
        let finished_at = SystemTime::now();

        write_later(&file, finished_at, Duration::from_millis(1500));

        assert!(unchanged_since(&file, finished_at));
    }

    #[test]
    fn undo_keeps_a_changed_copy_and_a_different_item_at_its_path() {
        let root = tempfile::tempdir().unwrap();
        let changed = root.path().join("changed.txt");
        let replaced = root.path().join("replaced.txt");
        std::fs::write(&changed, b"copy").unwrap();
        std::fs::write(&replaced, b"copy").unwrap();
        let completed_at = SystemTime::now();
        let recorded = events(|sender| {
            record_copies(
                vec![changed.clone(), replaced.clone()],
                0,
                &HashSet::new(),
                completed_at,
                sender,
            )
        });
        let (items, _, finished_at) = copy_entry(&recorded);
        write_later(&changed, finished_at, Duration::from_secs(3));
        std::fs::remove_file(&replaced).unwrap();
        std::fs::write(&replaced, b"another").unwrap();

        let events = events(|sender| {
            handle_undo_copy(
                items,
                finished_at,
                SendHwnd(windows::Win32::Foundation::HWND::default()),
                sender,
            )
        });

        assert!(changed.exists());
        assert_eq!(std::fs::read(&replaced).unwrap(), b"another");
        let messages: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                FileOperationResult::OperationFailed { message } => Some(message.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            messages,
            [
                rust_i18n::t!("undo.copy_changed", count = 1).to_string(),
                rust_i18n::t!("undo.copy_failed", count = 1).to_string(),
            ]
        );
        assert!(!events
            .iter()
            .any(|event| matches!(event, FileOperationResult::DeleteCompleted { .. })));
    }
}
