use super::*;
use crate::{cache::CacheMode, directories, moving, plan, platform};
use std::sync::atomic::Ordering;

#[test]
fn copy_rejects_a_merge_target_swapped_during_a_later_decision() {
    check_late_swap(false, false, Some(ConflictAction::Merge));
}

#[test]
fn move_rejects_a_merge_target_swapped_during_a_later_decision() {
    check_late_swap(true, false, Some(ConflictAction::Merge));
}

#[test]
fn move_never_takes_a_link_from_a_substituted_merge_source() {
    check_late_swap(true, true, Some(ConflictAction::Merge));
}

#[test]
fn copy_rejects_a_substituted_merge_source_even_with_the_same_file() {
    check_late_swap(false, true, Some(ConflictAction::Merge));
}

#[test]
fn copy_rejects_a_substituted_keep_both_source() {
    check_late_swap(false, true, Some(ConflictAction::KeepBoth));
}

#[test]
fn move_rejects_a_substituted_keep_both_source() {
    check_late_swap(true, true, Some(ConflictAction::KeepBoth));
}

#[test]
fn copy_rejects_a_substituted_source_for_a_new_root() {
    check_late_swap(false, true, None);
}

#[test]
fn move_rejects_a_substituted_source_for_a_new_root() {
    check_late_swap(true, true, None);
}

fn check_late_swap(moving: bool, swap_source: bool, action: Option<ConflictAction>) {
    let (root, source, target) = fixture();
    let merged = target.join("source");
    let gate = root.path().join("gate.bin");
    let original = root.path().join("original");
    let submitted = source.join("..").join("source");
    if action.is_some() {
        fs::create_dir(&merged).unwrap();
    }
    fs::write(source.join("incoming.bin"), b"input").unwrap();
    fs::write(&gate, b"gate").unwrap();
    fs::write(target.join("gate.bin"), b"existing").unwrap();
    let swapped = if swap_source { &source } else { &merged };
    let reported = match (swap_source, moving) {
        (true, true) => submitted.clone(),
        (true, false) => fs::canonicalize(&source).unwrap(),
        (false, _) => merged.clone(),
    };
    let (result, progress, requests) = run_with(
        if moving {
            crate::move_with_conflicts
        } else {
            copy_with_conflicts
        },
        vec![submitted, gate],
        target.clone(),
        |request| {
            if request.kind == ConflictKind::Directory {
                return (action.unwrap(), false);
            }
            assert!(request.source.ends_with("gate.bin"));
            fs::rename(swapped, &original).unwrap();
            fs::create_dir(swapped).unwrap();
            fs::write(swapped.join("other.bin"), b"other").unwrap();
            if swap_source {
                // Even the file identity, size and timestamps still match.
                fs::hard_link(original.join("incoming.bin"), source.join("incoming.bin")).unwrap();
            }
            (ConflictAction::Skip, false)
        },
    );
    if action.is_some() {
        assert_eq!(requests, [ConflictKind::Directory, ConflictKind::File]);
    } else {
        assert_eq!(requests, [ConflictKind::File]);
    }
    let summary = result.unwrap();
    assert_eq!((summary.files_copied, summary.files_moved), (0, 0));
    assert_eq!(summary.failures, 1);
    assert_eq!(
        summary.failed_items[0].path.as_os_str(),
        reported.as_os_str()
    );
    assert_eq!(summary.items_skipped, 1);
    assert_eq!(summary.merged_roots, 0);
    assert!(summary.merged_directories.is_empty());
    assert!(summary.destinations.is_empty());
    assert!(summary.moved_pairs.is_empty());
    assert_eq!(progress.work(), (0, 5));
    assert_eq!(progress.directories_created.load(Ordering::Relaxed), 0);
    assert_eq!(fs::read(source.join("incoming.bin")).unwrap(), b"input");
    assert_eq!(fs::read(swapped.join("other.bin")).unwrap(), b"other");
    assert_eq!(fs::read(target.join("gate.bin")).unwrap(), b"existing");
    assert_eq!(merged.exists(), action.is_some());
    assert!(!target.join("source (2)").exists());
    assert!(!merged.join("incoming.bin").exists());
}

#[test]
fn keep_both_keeps_its_new_name_and_does_not_count_as_a_merge() {
    for transfer in [copy_with_conflicts, crate::move_with_conflicts] {
        let (_root, source, target) = fixture();
        fs::create_dir(target.join("source")).unwrap();
        fs::write(source.join("incoming.bin"), b"input").unwrap();
        let (result, _, requests) = run_with(transfer, vec![source], target.clone(), |_| {
            (ConflictAction::KeepBoth, false)
        });
        let summary = result.unwrap();
        assert_eq!(requests, [ConflictKind::Directory]);
        assert_eq!((summary.failures, summary.merged_roots), (0, 0));
        assert!(summary.merged_directories.is_empty());
        assert_eq!(fs::read_dir(target.join("source")).unwrap().count(), 0);
        assert_eq!(
            fs::read(target.join("source (2)/incoming.bin")).unwrap(),
            b"input"
        );
    }
}

#[test]
fn failed_preparation_preserves_move_alias_and_canonical_copy_path() {
    for moving in [true, false] {
        let (root, source, target) = fixture();
        let new_root = root.path().join("new");
        let gate = root.path().join("gate.bin");
        let merged = target.join("source");
        let submitted = target.join("..").join("target");
        fs::create_dir(&new_root).unwrap();
        fs::create_dir(&merged).unwrap();
        fs::write(&gate, b"input").unwrap();
        fs::write(target.join("gate.bin"), b"existing").unwrap();

        let (result, progress, requests) = run_with(
            if moving {
                crate::move_with_conflicts
            } else {
                copy_with_conflicts
            },
            vec![new_root.clone(), source, gate],
            submitted.clone(),
            |request| {
                if request.kind == ConflictKind::Directory {
                    return (ConflictAction::Merge, false);
                }
                assert!(request.source.ends_with("gate.bin"));
                fs::rename(&merged, root.path().join("original")).unwrap();
                fs::create_dir(&merged).unwrap();
                (ConflictAction::Skip, false)
            },
        );
        assert_eq!(requests, [ConflictKind::Directory, ConflictKind::File]);
        let summary = result.unwrap();
        assert_eq!(summary.failures, 1);
        assert_eq!(summary.failed_items[0].path, submitted.join("source"));
        assert_eq!(progress.directories_created.load(Ordering::Relaxed), 1);
        assert!(new_root.is_dir() && target.join("new").is_dir());
        assert!(summary.moved_pairs.is_empty());
        let expected = if moving {
            submitted.join("new")
        } else {
            fs::canonicalize(&target).unwrap().join("new")
        };
        assert_eq!(summary.destinations.len(), 1);
        assert_eq!(summary.destinations[0].as_os_str(), expected.as_os_str());
    }
}

#[test]
fn creating_a_child_rechecks_the_already_prepared_merge() {
    let (root, source, target) = fixture();
    let merged = target.join("source");
    fs::create_dir(&merged).unwrap();
    fs::create_dir(source.join("empty")).unwrap();
    let (result, progress, _) = run_with(plan::build_interactive, vec![source], target, |_| {
        (ConflictAction::Merge, false)
    });
    let plan = result.unwrap();
    let mut summary = Summary::default();
    let mut prepare = |index: usize| {
        directories::prepare(
            &plan.directories[index],
            &plan.report,
            &progress,
            &mut summary,
        )
    };
    assert!(prepare(0));
    let original = root.path().join("original");
    {
        // The checked handles must exclude renames even with no open children.
        let merge = plan.directories[0].merges.as_ref().unwrap();
        let _pins = merge.pin_target(&plan.directories[0].destination).unwrap();
        assert!(fs::rename(&merged, &original).is_err());
    }
    fs::rename(&merged, original).unwrap();
    fs::create_dir(&merged).unwrap();
    assert!(!prepare(1));
    assert_eq!(summary.failures, 1);
    assert_eq!(summary.merged_roots, 0);
    assert_eq!(summary.merged_directories, std::slice::from_ref(&merged));
    assert_eq!(progress.directories_created.load(Ordering::Relaxed), 0);
    assert!(!merged.join("empty").exists());
}

#[test]
fn a_prepared_source_is_checked_again_before_moving_an_identical_child() {
    let (root, source, target) = fixture();
    let merged = target.join("source");
    let original = root.path().join("original");
    fs::create_dir(&merged).unwrap();
    fs::write(source.join("incoming.bin"), b"input").unwrap();
    let (result, progress, _) = run_with(plan::build_move, vec![source.clone()], target, |_| {
        (ConflictAction::Merge, false)
    });
    let plan = result.unwrap();
    let mut summary = Summary::default();
    assert!(directories::prepare(
        &plan.directories[0],
        &plan.report,
        &progress,
        &mut summary
    ));
    {
        let _pins = plan.directories[0].source.as_ref().unwrap().pin().unwrap();
        assert!(fs::rename(&source, &original).is_err());
    }
    fs::rename(&source, &original).unwrap();
    fs::create_dir(&source).unwrap();
    fs::hard_link(original.join("incoming.bin"), source.join("incoming.bin")).unwrap();
    assert!(moving::transfer(&plan.files[0], &progress, None, CacheMode::Buffered).is_err());
    assert_eq!(fs::read(source.join("incoming.bin")).unwrap(), b"input");
    assert!(!merged.join("incoming.bin").exists());
}

#[test]
fn move_rechecks_intermediate_source_directories_before_transfer_and_removal() {
    let (root, source, target) = fixture();
    let outer = source.join("outer");
    let inner = outer.join("inner");
    fs::create_dir_all(inner.join("empty")).unwrap();
    fs::write(inner.join("incoming.bin"), b"input").unwrap();
    let progress = Progress::default();
    let plan = plan::build_move(&[source], &target, &progress).unwrap();
    let mut summary = Summary::default();
    for directory in &plan.directories {
        assert!(directories::prepare(
            directory,
            &plan.report,
            &progress,
            &mut summary
        ));
    }
    // Preserve both the file and its immediate parent under a new ancestor.
    let saved = root.path().join("saved");
    fs::rename(&outer, &saved).unwrap();
    fs::create_dir(&outer).unwrap();
    fs::rename(saved.join("inner"), &inner).unwrap();
    assert!(moving::transfer(&plan.files[0], &progress, None, CacheMode::Buffered).is_err());
    moving::cleanup(&plan, &progress, &mut summary);
    assert!(summary.moved_pairs.is_empty());
    assert!(inner.join("empty").is_dir());
    assert_eq!(fs::read(inner.join("incoming.bin")).unwrap(), b"input");
    assert!(!plan.files[0].destination.exists());
}

#[test]
fn prepared_inner_merge_cannot_authorize_a_different_outer_directory() {
    for moving in [false, true] {
        let (root, source, target) = fixture();
        let merged = target.join("source");
        fs::create_dir(source.join("inner")).unwrap();
        fs::create_dir_all(merged.join("inner")).unwrap();
        fs::write(source.join("inner/incoming.bin"), b"input").unwrap();
        let (result, progress, _) = run_with(
            if moving {
                plan::build_move
            } else {
                plan::build_interactive
            },
            vec![source.clone()],
            target,
            |_| (ConflictAction::Merge, true),
        );
        let plan = result.unwrap();
        let mut summary = Summary::default();
        for directory in &plan.directories {
            assert!(directories::prepare(
                directory,
                &plan.report,
                &progress,
                &mut summary
            ));
        }
        let original = root.path().join("original");
        fs::rename(&merged, &original).unwrap();
        fs::create_dir(&merged).unwrap();
        fs::rename(original.join("inner"), merged.join("inner")).unwrap();
        let item = &plan.files[0];
        if moving {
            assert!(moving::transfer(item, &progress, None, CacheMode::Buffered).is_err());
        } else {
            assert!(platform::copy_file(item, &progress).is_err());
        }
        assert_eq!(fs::read_dir(merged.join("inner")).unwrap().count(), 0);
        assert_eq!(
            fs::read(source.join("inner/incoming.bin")).unwrap(),
            b"input"
        );
        assert_eq!(progress.bytes_copied.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn cleanup_retains_an_empty_source_if_its_prepared_merge_was_replaced() {
    let (root, source, target) = fixture();
    let merged = target.join("source");
    fs::create_dir(&merged).unwrap();
    let (result, progress, _) = run_with(plan::build_move, vec![source.clone()], target, |_| {
        (ConflictAction::Merge, false)
    });
    let plan = result.unwrap();
    let mut summary = Summary::default();
    assert!(directories::prepare(
        &plan.directories[0],
        &plan.report,
        &progress,
        &mut summary
    ));
    fs::rename(&merged, root.path().join("original")).unwrap();
    fs::create_dir(&merged).unwrap();
    moving::cleanup(&plan, &progress, &mut summary);
    assert!(source.is_dir());
    assert_eq!(summary.merged_roots, 0);
    assert!(summary.moved_pairs.is_empty());
    assert_eq!(summary.failures, 1);
    assert_eq!(progress.sources_retained.load(Ordering::Relaxed), 1);
    assert_eq!(progress.directories_moved.load(Ordering::Relaxed), 0);
}
