//! Records which moved items can go back, and moves them back on undo.

use super::{sanitize_operation_path, FileOperationResult};
use crate::domain::undo::{MovedItem, UndoEntry};
use crate::infrastructure::windows::shell_operations::{
    comparable_path, item_identity, move_back, MoveBackError,
};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

/// The paths in `dest_folder` that a move or copy of `paths` would take and
/// that already exist. An item that ends up on one of them merged into or
/// replaced something, which undo would not restore.
pub(super) fn occupied_destinations(paths: &[PathBuf], dest_folder: &Path) -> HashSet<String> {
    paths
        .iter()
        .filter_map(|path| path.file_name())
        .map(|name| dest_folder.join(name))
        .filter(|candidate| std::fs::symlink_metadata(candidate).is_ok())
        .map(|candidate| comparable_path(&candidate))
        .collect()
}

fn is_gone(path: &Path) -> bool {
    matches!(std::fs::symlink_metadata(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

/// The requested items that left their source although the move did not
/// report where they went.
pub(super) fn unreported_moves(sources: &[PathBuf], moved: &[(PathBuf, PathBuf)]) -> usize {
    let reported: HashSet<String> = moved
        .iter()
        .map(|(source, _)| comparable_path(source))
        .collect();
    sources
        .iter()
        .filter(|source| is_gone(source) && !reported.contains(&comparable_path(source)))
        .count()
}

/// Records a move of `moved` (`(source, final path)` pairs) plus `untracked`
/// other requested items it changed without a known final path, such as
/// folders of which only some contents moved. Only items that left their
/// source for a path that was free can go back; the entry is recorded even
/// when none can, so Ctrl+Z never silently undoes an older operation instead
/// of this one.
pub(super) fn record_moves(
    moved: Vec<(PathBuf, PathBuf)>,
    untracked: usize,
    occupied: &HashSet<String>,
    sender: &Sender<FileOperationResult>,
) {
    if moved.is_empty() && untracked == 0 {
        return;
    }
    let changed = moved.len() + untracked;
    let items: Vec<MovedItem> = moved
        .into_iter()
        .filter(|(from, to)| !occupied.contains(&comparable_path(to)) && is_gone(from))
        .filter_map(|(from, to)| {
            let identity = item_identity(&to).ok()?;
            Some(MovedItem { from, to, identity })
        })
        .collect();
    let left_behind = changed - items.len();
    let _ = sender.send(FileOperationResult::UndoRecorded(UndoEntry::Move {
        items,
        left_behind,
    }));
}

/// Moves the items back and reports each original folder as the destination
/// of a move so views, tags and caches follow.
pub(super) fn handle_undo_move(items: Vec<MovedItem>, sender: &Sender<FileOperationResult>) {
    let mut returned: BTreeMap<PathBuf, Vec<(PathBuf, PathBuf)>> = BTreeMap::new();
    let (mut other_drive, mut failed) = (0, 0);
    for item in items {
        // Validation keeps the item itself unresolved, so a moved link goes back
        // as the link, not as its target.
        let (Ok(current), Ok(original)) = (
            sanitize_operation_path(&item.to),
            sanitize_operation_path(&item.from),
        ) else {
            failed += 1;
            continue;
        };
        match move_back(&current, &original, item.identity) {
            Ok(()) => {
                if let Some(folder) = original.parent() {
                    returned
                        .entry(folder.to_path_buf())
                        .or_default()
                        .push((current, original));
                }
            }
            Err(MoveBackError::OtherDrive) => other_drive += 1,
            Err(MoveBackError::Gone | MoveBackError::Blocked) => failed += 1,
        }
    }

    let completed_at = crate::infrastructure::windows::file_flags::WriteCompletion::now();
    let count: usize = returned.values().map(Vec::len).sum();
    for (dest_folder, pairs) in returned {
        let mut source_folders: Vec<PathBuf> = pairs
            .iter()
            .filter_map(|(current, _)| current.parent().map(Path::to_path_buf))
            .collect();
        source_folders.sort();
        source_folders.dedup();
        let _ = sender.send(FileOperationResult::MoveBatchCompleted {
            source_folders,
            dest_folder,
            moved_files: pairs.iter().map(|(current, _)| current.clone()).collect(),
            known_moved_pairs: pairs,
            fast_moved_directory: None,
            clipboard_paste_token: None,
            completed_at,
        });
    }
    if count > 0 {
        let _ = sender.send(FileOperationResult::UndoMoveCompleted { count });
    }
    for (count, key) in [
        (other_drive, "undo.move_other_drive"),
        (failed, "undo.move_failed"),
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

    fn events(run: impl FnOnce(&Sender<FileOperationResult>)) -> Vec<FileOperationResult> {
        let (sender, receiver) = std::sync::mpsc::channel();
        run(&sender);
        receiver.try_iter().collect()
    }

    fn recorded(events: &[FileOperationResult]) -> Vec<&UndoEntry> {
        events
            .iter()
            .filter_map(|event| match event {
                FileOperationResult::UndoRecorded(entry) => Some(entry),
                _ => None,
            })
            .collect()
    }

    /// Moves `name` from `source` to `target` the way a finished move leaves it.
    fn moved_file(source: &Path, target: &Path, name: &str) -> (PathBuf, PathBuf) {
        let from = source.join(name);
        let to = target.join(name);
        std::fs::rename(&from, &to).unwrap();
        (from, to)
    }

    #[test]
    fn only_sources_that_left_without_a_reported_destination_are_unreported() {
        let root = tempfile::tempdir().unwrap();
        let reported = root.path().join("reported.txt");
        let unreported = root.path().join("unreported.txt");
        let kept = root.path().join("kept.txt");
        std::fs::write(&kept, b"kept").unwrap();
        let moved = vec![(reported.clone(), root.path().join("elsewhere.txt"))];

        assert_eq!(unreported_moves(&[reported, unreported, kept], &moved), 1);
    }

    #[test]
    fn a_move_onto_an_existing_path_is_recorded_but_cannot_go_back() {
        let root = tempfile::tempdir().unwrap();
        let (source, target) = (root.path().join("source"), root.path().join("target"));
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(source.join("new.txt"), b"new").unwrap();
        std::fs::write(source.join("same.txt"), b"source").unwrap();
        std::fs::write(target.join("same.txt"), b"target").unwrap();
        let paths = [source.join("new.txt"), source.join("same.txt")];
        let occupied = occupied_destinations(&paths, &target);
        let moved = vec![
            moved_file(&source, &target, "new.txt"),
            moved_file(&source, &target, "same.txt"),
        ];

        let events = events(|sender| record_moves(moved, 0, &occupied, sender));

        let [UndoEntry::Move { items, left_behind }] = recorded(&events)[..] else {
            panic!("one move entry expected");
        };
        let kept: Vec<_> = items.iter().map(|item| item.from.clone()).collect();
        assert_eq!(kept, [source.join("new.txt")]);
        assert_eq!(*left_behind, 1);
    }

    #[test]
    fn a_move_that_moved_nothing_is_not_recorded() {
        let events = events(|sender| record_moves(Vec::new(), 0, &HashSet::new(), sender));
        assert!(events.is_empty());
    }

    #[test]
    fn undo_moves_items_back_and_reports_the_original_folder() {
        let root = tempfile::tempdir().unwrap();
        let (source, target) = (root.path().join("source"), root.path().join("target"));
        std::fs::create_dir_all(source.join("folder")).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(source.join("folder").join("inner.txt"), b"1").unwrap();
        std::fs::write(source.join("file.txt"), b"2").unwrap();
        let moved = vec![
            moved_file(&source, &target, "folder"),
            moved_file(&source, &target, "file.txt"),
        ];
        let recorded_events = events(|sender| record_moves(moved, 0, &HashSet::new(), sender));
        let [UndoEntry::Move { items, .. }] = recorded(&recorded_events)[..] else {
            panic!("one move entry expected");
        };

        let events = events(|sender| handle_undo_move(items.clone(), sender));

        assert_eq!(
            std::fs::read(source.join("folder").join("inner.txt")).unwrap(),
            b"1"
        );
        assert_eq!(std::fs::read(source.join("file.txt")).unwrap(), b"2");
        assert!(std::fs::read_dir(&target).unwrap().next().is_none());
        assert!(events.iter().any(|event| matches!(
            event,
            FileOperationResult::MoveBatchCompleted { known_moved_pairs, .. }
                if known_moved_pairs.len() == 2
        )));
        assert!(events
            .iter()
            .any(|event| matches!(event, FileOperationResult::UndoMoveCompleted { count: 2 })));
    }

    #[test]
    fn undo_leaves_an_item_whose_original_path_was_taken() {
        let root = tempfile::tempdir().unwrap();
        let (source, target) = (root.path().join("source"), root.path().join("target"));
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(source.join("file.txt"), b"moved").unwrap();
        let moved = vec![moved_file(&source, &target, "file.txt")];
        let recorded_events = events(|sender| record_moves(moved, 0, &HashSet::new(), sender));
        let [UndoEntry::Move { items, .. }] = recorded(&recorded_events)[..] else {
            panic!("one move entry expected");
        };
        std::fs::write(source.join("file.txt"), b"newcomer").unwrap();

        let events = events(|sender| handle_undo_move(items.clone(), sender));

        assert_eq!(std::fs::read(source.join("file.txt")).unwrap(), b"newcomer");
        assert_eq!(std::fs::read(target.join("file.txt")).unwrap(), b"moved");
        let expected = rust_i18n::t!("undo.move_failed", count = 1).to_string();
        assert!(events.iter().any(|event| matches!(
            event,
            FileOperationResult::OperationFailed { message } if *message == expected
        )));
    }

    #[test]
    fn undo_moves_a_link_back_as_the_link_and_leaves_its_target_alone() {
        let root = tempfile::tempdir().unwrap();
        let (source, target) = (root.path().join("source"), root.path().join("target"));
        let linked = root.path().join("linked");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(&linked).unwrap();
        // A junction needs no privilege, unlike a symbolic link.
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(source.join("link"))
            .arg(&linked)
            .output()
            .expect("mklink");
        assert!(made.status.success());
        let moved = vec![moved_file(&source, &target, "link")];
        let recorded_events = events(|sender| record_moves(moved, 0, &HashSet::new(), sender));
        let [UndoEntry::Move { items, .. }] = recorded(&recorded_events)[..] else {
            panic!("one move entry expected");
        };

        let events = events(|sender| handle_undo_move(items.clone(), sender));

        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        let link = std::fs::symlink_metadata(source.join("link")).unwrap();
        assert_ne!(link.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT, 0);
        assert!(linked.is_dir());
        assert!(events
            .iter()
            .any(|event| matches!(event, FileOperationResult::UndoMoveCompleted { count: 1 })));
    }
}
