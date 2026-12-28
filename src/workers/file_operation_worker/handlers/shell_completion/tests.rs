//! Exercise the handlers' preflight and completion with synthetic Shell reports.
use super::*;
use crate::domain::undo::UndoEntry;
use crate::infrastructure::windows::{
    relative_file::test_junction, shell_operations::item_identity,
};
use std::{fs, sync::mpsc};

mod late_occupancy;

fn folders() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    let target = temp.path().join("target");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&target).unwrap();
    (temp, source, target)
}

fn tracked(transferred: Vec<Pair>) -> ShellTransferOutcome {
    ShellTransferOutcome {
        succeeded: true,
        tracked: true,
        transferred,
    }
}

fn probe(moving: bool, paths: &[PathBuf], folder: &Path) -> Targets<WriteCompletion> {
    let targets = if moving {
        Targets::for_move(paths, folder)
    } else {
        Targets::for_copy(paths, folder, false)
    };
    targets.completed(WriteCompletion::now())
}

fn publish(moving: bool, source: &Path, dest: &Path) {
    if moving {
        fs::rename(source, dest).unwrap();
    } else {
        fs::copy(source, dest).unwrap();
    }
}

#[test]
fn tracked_batches_exclude_late_occupants_and_keep_the_real_paths_for_undo() {
    for moving in [false, true] {
        let (_temp, source, target) = folders();
        let names = ["skipped.bin", "renamed.bin", "actual.bin"];
        let original = fs::canonicalize(&source).unwrap();
        let paths = names.map(|name| original.join(name));
        for path in &paths {
            fs::write(path, b"source").unwrap();
        }
        let existing = batch_outcome::existing_paths(&paths);
        let targets = probe(moving, &paths, &target);
        assert_eq!(targets.candidates.len(), 3);

        for name in &names[..2] {
            fs::write(target.join(name), b"other").unwrap();
        }
        let folder = fs::canonicalize(&target).unwrap();
        let kept = folder.join("renamed (2).bin");
        let actual = folder.join("actual.bin");
        publish(moving, &paths[1], &kept);
        publish(moving, &paths[2], &actual);
        let outcome = tracked(vec![
            (paths[1].clone(), kept.clone()),
            (paths[2].clone(), actual.clone()),
        ]);
        let (tx, rx) = mpsc::channel();
        if moving {
            targets.finish_move_batch(
                HashSet::from([original]),
                folder,
                batch_outcome::completed_sources(existing),
                None,
                outcome,
                &tx,
            );
            let FileOperationResult::UndoRecorded(UndoEntry::Move {
                items,
                left_behind: 0,
            }) = rx.try_recv().unwrap()
            else {
                panic!("Missing move undo");
            };
            assert_eq!(items.len(), 2);
            for (i, dest) in [kept, actual].into_iter().enumerate() {
                assert_eq!(items[i].from, paths[i + 1]);
                assert_eq!(items[i].to, dest);
                assert_eq!(items[i].identity, item_identity(&dest).unwrap());
            }
            let FileOperationResult::MoveBatchCompleted {
                source_folders,
                dest_folder,
                moved_files,
                known_moved_pairs,
                clipboard_paste_token: None,
                ..
            } = rx.try_recv().unwrap()
            else {
                panic!("Missing partial move refresh");
            };
            assert_eq!(source_folders, std::slice::from_ref(&source));
            assert_eq!(dest_folder, target);
            assert_eq!(
                moved_files,
                [source.join("renamed.bin"), source.join("actual.bin")]
            );
            assert_eq!(
                known_moved_pairs,
                [(source.join("actual.bin"), target.join("actual.bin"))]
            );
        } else {
            assert!(!super::super::copied_every_item(&outcome, &paths));
            targets.finish_copy(paths.len(), folder, outcome, &tx);
            let FileOperationResult::UndoRecorded(UndoEntry::Copy {
                items,
                left_behind: 0,
                ..
            }) = rx.try_recv().unwrap()
            else {
                panic!("Missing copy undo");
            };
            assert_eq!(items.len(), 2);
            for (item, dest) in items.iter().zip([kept, actual]) {
                assert_eq!(item.path, dest);
                assert_eq!(item.identity, item_identity(&dest).unwrap());
            }
            assert!(matches!(rx.try_recv().unwrap(),
                FileOperationResult::CopyCompleted { dest_folder, copied_dests, .. }
                    if dest_folder == target && copied_dests == [target.join("actual.bin")]
            ));
        }
        assert!(rx.try_recv().is_err());
    }
}

#[test]
fn single_completions_distinguish_skips_renames_exact_matches_and_no_tracking() {
    for moving in [false, true] {
        for (has_sink, final_name, include) in [
            (true, None, false),
            (true, Some("item (2).bin"), false),
            (true, Some("item.bin"), true),
            (false, Some("item.bin"), true),
        ] {
            let (_temp, source, target) = folders();
            let path = source.join("item.bin");
            let predicted = target.join("item.bin");
            fs::write(&path, b"source").unwrap();
            let targets = probe(moving, std::slice::from_ref(&path), &target);
            if !include {
                fs::write(&predicted, b"other").unwrap();
            }
            let mut outcome = ShellTransferOutcome {
                succeeded: true,
                tracked: has_sink,
                transferred: Vec::new(),
            };
            if let Some(name) = final_name {
                let dest = target.join(name);
                publish(moving, &path, &dest);
                if has_sink {
                    outcome.transferred.push((path.clone(), dest));
                }
            }
            let (tx, rx) = mpsc::channel();
            if moving {
                targets.finish_move(path.clone(), target.clone(), outcome, &tx);
            } else {
                targets.finish_copy(1, target.clone(), outcome, &tx);
            }
            if final_name.is_some() {
                let FileOperationResult::UndoRecorded(entry) = rx.try_recv().unwrap() else {
                    panic!("Missing undo entry");
                };
                if !has_sink {
                    assert!(matches!(
                        entry,
                        UndoEntry::Move { left_behind: 1, .. }
                            | UndoEntry::Copy { left_behind: 1, .. }
                    ));
                }
            }
            let expected = include.then_some(predicted);
            match rx.try_recv().unwrap() {
                FileOperationResult::MoveCompleted {
                    source_folder,
                    dest_folder,
                    source_path,
                    moved_dest,
                    ..
                } if moving => {
                    assert_eq!(source_folder, source);
                    assert_eq!(dest_folder, target);
                    assert_eq!(source_path, path);
                    assert_eq!(moved_dest, expected);
                }
                FileOperationResult::CopyCompleted {
                    dest_folder,
                    copied_dests,
                    ..
                } if !moving => {
                    assert_eq!(dest_folder, target);
                    assert_eq!(copied_dests, expected.as_slice());
                }
                _ => panic!("Missing refresh"),
            }
            assert!(rx.try_recv().is_err());
        }
    }
}

#[test]
fn only_new_files_and_folders_qualify_even_if_replacements_and_merges_are_reported() {
    let (_temp, source, target) = folders();
    let paths = ["new", "merged", "new.bin", "existing.bin"].map(|name| source.join(name));
    fs::create_dir(&paths[0]).unwrap();
    fs::create_dir(&paths[1]).unwrap();
    fs::write(&paths[2], b"new").unwrap();
    fs::write(&paths[3], b"replacement").unwrap();
    fs::create_dir(target.join("merged")).unwrap();
    fs::write(target.join("existing.bin"), b"existing").unwrap();
    let report = tracked(
        paths
            .iter()
            .map(|path| (path.clone(), target.join(path.file_name().unwrap())))
            .collect(),
    );
    let expected = [report.transferred[0].clone(), report.transferred[2].clone()];
    for moving in [false, true] {
        let mut targets = probe(moving, &paths, &target);
        targets.confirm(&ShellTransferOutcome {
            succeeded: true,
            ..Default::default()
        });
        assert_eq!(targets.candidates, expected);
        targets.confirm(&report);
        assert_eq!(targets.candidates, expected);
    }
    assert!(Targets::for_copy(&paths, &target, true)
        .candidates
        .is_empty());
}

#[test]
fn verbatim_and_case_aliases_match_but_distinct_unicode_names_do_not() {
    let source = Path::new(r"C:\Source");
    let target = Path::new(r"\\Server\Share\Target");
    let actual = PathBuf::from(r"\\?\UNC\Server\Share\Target\ITEM.bin");
    let dotted = "\u{130}tem.bin";
    let other = target.join("i\u{307}tem.bin");
    assert_eq!(
        comparable_path(&target.join(dotted)),
        comparable_path(&other)
    );
    let mut targets = Targets {
        candidates: vec![
            (source.join("item.bin"), target.join("item.bin")),
            (source.join(dotted), target.join(dotted)),
        ],
        occupied: HashSet::new(),
        completed_at: WriteCompletion::now(),
    };
    targets.confirm(&tracked(vec![
        (PathBuf::from(r"\\?\C:\source\item.bin"), actual.clone()),
        (source.join(dotted), other),
    ]));
    assert_eq!(targets.candidates, [(source.join("item.bin"), actual)]);
    assert_eq!(
        watcher_path(targets.candidates.pop().unwrap().1),
        target.join("ITEM.bin")
    );
}

#[test]
fn ambiguous_requests_and_ambiguous_or_mismatched_reports_never_authorize_cleanup() {
    let (_temp, source, target) = folders();
    let a = source.join("a.bin");
    let b = source.join("b.bin");
    let to_a = target.join("a.bin");
    let to_b = target.join("b.bin");
    fs::write(&a, b"a").unwrap();
    fs::write(&b, b"b").unwrap();
    for moving in [false, true] {
        // One request has no source metadata and no callback. Its name still conflicts.
        let paths = [a.clone(), source.join("other").join("A.BIN")];
        let mut targets = probe(moving, &paths, &target);
        targets.confirm(&tracked(vec![(a.clone(), to_a.clone())]));
        assert!(targets.candidates.is_empty());
        for pairs in [
            vec![(b.clone(), to_a.clone()), (a.clone(), to_b.clone())],
            vec![(a.clone(), to_a.clone()), (a.clone(), to_b.clone())],
            vec![(a.clone(), to_a.clone()), (b.clone(), to_a.clone())],
        ] {
            let mut targets = probe(moving, &[a.clone(), b.clone()], &target);
            targets.confirm(&tracked(pairs));
            assert!(targets.candidates.is_empty());
        }
    }
}

#[test]
fn metadata_errors_and_dangling_junctions_do_not_prove_a_free_name() {
    let (_temp, source, target) = folders();
    let path = source.join("item");
    fs::create_dir(&path).unwrap();
    let invalid = target.join("invalid\0folder");
    let link = target.join("item");
    test_junction(&link, &target.join("absent")).unwrap();
    assert!(fs::symlink_metadata(&link).is_ok());
    assert!(fs::metadata(&link).is_err());
    for folder in [invalid, target] {
        assert!(new_destination(&path, &folder).is_none());
        for moving in [false, true] {
            let targets = probe(moving, std::slice::from_ref(&path), &folder);
            assert!(targets.candidates.is_empty());
        }
    }
}

#[test]
fn partial_move_requires_both_the_report_and_a_completed_source() {
    let (_temp, source, target) = folders();
    let paths = ["moved.bin", "retained.bin", "unreported.bin"].map(|name| source.join(name));
    for path in &paths {
        fs::write(path, b"source").unwrap();
    }
    let existing = batch_outcome::existing_paths(&paths);
    let targets = probe(true, &paths, &target);
    let mut outcome = tracked(vec![
        (paths[0].clone(), target.join("moved.bin")),
        (paths[1].clone(), target.join("retained.bin")),
    ]);
    outcome.succeeded = false;
    publish(true, &paths[0], &target.join("moved.bin"));
    publish(false, &paths[1], &target.join("retained.bin"));
    fs::rename(&paths[2], source.join("elsewhere.bin")).unwrap();
    fs::write(target.join("unreported.bin"), b"other").unwrap();
    let (tx, rx) = mpsc::channel();
    targets.finish_move_batch(
        HashSet::from([source]),
        target.clone(),
        batch_outcome::completed_sources(existing),
        None,
        outcome,
        &tx,
    );
    assert!(matches!(
        rx.try_recv().unwrap(),
        FileOperationResult::UndoRecorded(UndoEntry::Move { left_behind: 2, .. })
    ));
    assert!(matches!(rx.try_recv().unwrap(),
        FileOperationResult::MoveBatchCompleted { moved_files, known_moved_pairs, .. }
            if moved_files == [paths[0].clone(), paths[2].clone()]
                && known_moved_pairs == [(paths[0].clone(), target.join("moved.bin"))]
    ));
}

#[test]
fn failed_single_transfers_still_record_undo_before_reporting_the_error() {
    for moving in [false, true] {
        let (_temp, source, target) = folders();
        let path = source.join("item.bin");
        fs::write(&path, b"source").unwrap();
        let targets = probe(moving, std::slice::from_ref(&path), &target);
        let dest = target.join("item.bin");
        publish(moving, &path, &dest);
        let mut outcome = tracked(vec![(path.clone(), dest)]);
        outcome.succeeded = false;
        let (tx, rx) = mpsc::channel();
        if moving {
            targets.finish_move(path, target, outcome, &tx);
        } else {
            targets.finish_copy(1, target, outcome, &tx);
        }
        assert!(matches!(
            rx.try_recv().unwrap(),
            FileOperationResult::UndoRecorded(_)
        ));
        assert!(matches!(
            rx.try_recv().unwrap(),
            FileOperationResult::OperationFailed { .. }
        ));
        assert!(rx.try_recv().is_err());
    }
}
