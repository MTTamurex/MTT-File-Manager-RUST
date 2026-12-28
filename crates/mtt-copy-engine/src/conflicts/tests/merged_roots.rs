use super::*;
use crate::{directories, move_with_conflicts, plan};
use std::sync::atomic::Ordering;

fn merge_and_skip_files(request: &Conflict) -> (ConflictAction, bool) {
    match request.kind {
        ConflictKind::Directory => (ConflictAction::Merge, true),
        ConflictKind::File => (ConflictAction::Skip, true),
        other => panic!("Unexpected conflict: {other:?}"),
    }
}

#[test]
fn skipping_the_only_child_keeps_the_prepared_listing_without_a_change() {
    for transfer in [copy_with_conflicts, move_with_conflicts] {
        let (_root, source, target) = fixture();
        let merged = target.join("source");
        fs::create_dir(&merged).unwrap();
        fs::write(source.join("child.bin"), b"input").unwrap();
        fs::write(merged.join("child.bin"), b"existing").unwrap();
        let (result, progress, requests) =
            run_with(transfer, vec![source.clone()], target, merge_and_skip_files);
        let summary = result.unwrap();
        assert_eq!(requests, [ConflictKind::Directory, ConflictKind::File]);
        assert_eq!((summary.failures, summary.items_skipped), (0, 1));
        assert_eq!(summary.merged_directories, std::slice::from_ref(&merged));
        assert_eq!(summary.merged_roots, 0);
        assert_eq!(progress.directories_created.load(Ordering::Relaxed), 0);
        assert_eq!((summary.files_copied, summary.directories_moved), (0, 0));
        assert!(summary.destinations.is_empty());
        assert!(summary.moved_pairs.is_empty());
        assert_eq!(fs::read(source.join("child.bin")).unwrap(), b"input");
        assert_eq!(fs::read(merged.join("child.bin")).unwrap(), b"existing");
    }
}

#[test]
fn mixed_roots_count_publications_creations_and_removals_once_each() {
    for moving in [false, true] {
        let (_root, source, target) = fixture();
        let names = ["skipped", "files", "folders", "empty", "new"];
        let roots: Vec<_> = names.iter().map(|name| source.join(name)).collect();
        for path in &roots {
            fs::create_dir(path).unwrap();
        }
        for name in &names[..4] {
            fs::create_dir(target.join(name)).unwrap();
        }
        fs::write(source.join("skipped/file.bin"), b"input").unwrap();
        fs::write(target.join("skipped/file.bin"), b"existing").unwrap();
        fs::create_dir(source.join("files/inner")).unwrap();
        fs::create_dir(target.join("files/inner")).unwrap();
        fs::write(source.join("files/inner/a.bin"), b"a").unwrap();
        fs::write(source.join("files/b.bin"), b"b").unwrap();
        fs::create_dir_all(source.join("folders/one/two")).unwrap();
        fs::write(source.join("new/file.bin"), b"new").unwrap();
        let (result, progress, _) = run_with(
            if moving {
                move_with_conflicts
            } else {
                copy_with_conflicts
            },
            roots,
            target.clone(),
            merge_and_skip_files,
        );
        let summary = result.unwrap();
        assert_eq!(summary.failures, 0, "{:?}", summary.first_error);
        assert_eq!(summary.items_skipped, 1);
        assert_eq!(summary.files_copied, 3);
        assert_eq!(progress.directories_created.load(Ordering::Relaxed), 3);
        assert_eq!(summary.merged_directories.len(), 5);
        assert!(target.join("folders/one/two").is_dir());
        assert!(source.join("skipped/file.bin").exists());
        assert_eq!(source.join("empty").exists(), !moving);
        // The empty merge changes only when its source directory is removed.
        assert_eq!(summary.merged_roots, 2 + usize::from(moving));
    }
}

#[test]
fn cancelled_preparation_counts_only_empty_directories_already_created() {
    for create_child in [false, true] {
        let (_root, source, target) = fixture();
        fs::create_dir_all(source.join("empty/child")).unwrap();
        fs::create_dir(target.join("source")).unwrap();
        let (result, progress, _) = run_with(
            plan::build_interactive,
            vec![source],
            target.clone(),
            merge_and_skip_files,
        );
        let plan = result.unwrap();
        let mut summary = Summary::default();
        for (index, directory) in plan.directories.iter().enumerate() {
            if index == 1 + usize::from(create_child) {
                progress.cancel();
            }
            if !directories::prepare(directory, &plan.report, &progress, &mut summary) {
                break;
            }
        }
        assert!(summary.cancelled);
        assert_eq!(summary.failures, 0);
        assert_eq!(summary.merged_directories, [target.join("source")]);
        assert_eq!(summary.merged_roots, usize::from(create_child));
        assert_eq!(target.join("source/empty").is_dir(), create_child);
        assert!(!target.join("source/empty/child").exists());
    }
}

#[test]
fn a_later_preparation_failure_preserves_an_earlier_empty_child_change() {
    let (root, source, target) = fixture();
    let later = root.path().join("later");
    let gate = root.path().join("gate.bin");
    fs::create_dir(source.join("empty")).unwrap();
    fs::create_dir(&later).unwrap();
    fs::create_dir(target.join("source")).unwrap();
    fs::create_dir(target.join("later")).unwrap();
    fs::write(&gate, b"input").unwrap();
    fs::write(target.join("gate.bin"), b"existing").unwrap();
    let (result, _, _) = run(vec![source, later, gate], target.clone(), |request| {
        if request.kind == ConflictKind::File {
            fs::rename(target.join("later"), root.path().join("saved")).unwrap();
        }
        merge_and_skip_files(request)
    });
    let summary = result.unwrap();
    assert_eq!(summary.failures, 1);
    assert_eq!(summary.merged_directories, [target.join("source")]);
    assert_eq!(summary.merged_roots, 1);
    assert!(target.join("source/empty").is_dir());
    assert!(summary.destinations.is_empty());
}

#[test]
fn partial_transfer_counts_only_the_root_with_a_published_file() {
    for transfer in [copy_with_conflicts, move_with_conflicts] {
        let (root, source, target) = fixture();
        let other = root.path().join("other");
        fs::create_dir(&other).unwrap();
        fs::create_dir(target.join("source")).unwrap();
        fs::create_dir(target.join("other")).unwrap();
        fs::write(source.join("good.bin"), b"input").unwrap();
        fs::write(other.join("bad.bin"), b"input").unwrap();
        fs::write(target.join("other/bad.bin"), b"old").unwrap();
        let (result, _, _) = run_with(
            transfer,
            vec![source, other.clone()],
            target.clone(),
            |request| {
                if request.kind == ConflictKind::File {
                    fs::write(other.join("bad.bin"), b"changed input").unwrap();
                    return (ConflictAction::Replace, false);
                }
                (ConflictAction::Merge, true)
            },
        );
        let summary = result.unwrap();
        assert_eq!((summary.failures, summary.files_copied), (1, 1));
        assert_eq!(summary.merged_directories.len(), 2);
        assert_eq!(summary.merged_roots, 1);
        assert_eq!(fs::read(target.join("other/bad.bin")).unwrap(), b"old");
        assert_eq!(fs::read(target.join("source/good.bin")).unwrap(), b"input");
    }
}
