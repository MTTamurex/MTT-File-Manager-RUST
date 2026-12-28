use super::*;

#[test]
fn copy_reports_only_the_late_root_replacement_in_destination_spelling() {
    check_late_replacement(false);
}

#[test]
fn move_reports_only_the_late_root_replacement_in_moved_pair_spelling() {
    check_late_replacement(true);
}

fn check_late_replacement(moving: bool) {
    let (_root, source, target) = fixture();
    let gate = source.join("gate.bin");
    let late = source.join("late.bin");
    let tree = source.join("tree");
    fs::create_dir(&tree).unwrap();
    fs::create_dir(target.join("tree")).unwrap();
    fs::write(&gate, b"keep both").unwrap();
    fs::write(&late, b"replacement").unwrap();
    fs::write(tree.join("nested.bin"), b"nested").unwrap();
    fs::write(target.join("gate.bin"), b"existing").unwrap();
    fs::write(target.join("tree/nested.bin"), b"old").unwrap();
    assert!(!target.join("late.bin").exists());

    // Preserve a caller spelling distinct from the resolved Windows path.
    let submitted = target.join("..").join("target");
    let (result, _, requests) = run_with(
        if moving {
            crate::move_with_conflicts
        } else {
            copy_with_conflicts
        },
        vec![gate, late.clone(), tree],
        submitted.clone(),
        |request| {
            if request.source.ends_with("gate.bin") {
                fs::write(target.join("late.bin"), b"appeared").unwrap();
                (ConflictAction::KeepBoth, false)
            } else if request.kind == ConflictKind::Directory {
                (ConflictAction::Merge, false)
            } else {
                (ConflictAction::Replace, false)
            }
        },
    );
    assert_eq!(
        requests,
        [
            ConflictKind::File,
            ConflictKind::File,
            ConflictKind::Directory,
            ConflictKind::File
        ]
    );
    let summary = result.unwrap();
    assert_eq!(summary.failures, 0, "{:?}", summary.first_error);
    assert_eq!(summary.files_copied, 3);
    assert_eq!(summary.files_moved, if moving { 3 } else { 0 });
    assert_eq!(summary.merged_roots, 1);
    assert_eq!(summary.merged_directories, [submitted.join("tree")]);
    let reported = if moving {
        submitted
    } else {
        fs::canonicalize(&target).unwrap()
    };
    assert_eq!(summary.replaced_roots, [reported.join("late.bin")]);
    let excluded = summary.replaced_roots[0].as_os_str();
    assert!(summary
        .destinations
        .iter()
        .any(|path| path.as_os_str() == excluded));
    assert!(summary
        .destinations
        .contains(&reported.join("gate (2).bin")));
    assert!(summary
        .destinations
        .contains(&reported.join("tree").join("nested.bin")));
    if moving {
        assert!(summary.moved_pairs.iter().any(|(source, destination)| {
            source == &late && destination.as_os_str() == excluded
        }));
    }
    assert_eq!(fs::read(target.join("gate.bin")).unwrap(), b"existing");
    assert_eq!(fs::read(target.join("gate (2).bin")).unwrap(), b"keep both");
    assert_eq!(fs::read(target.join("late.bin")).unwrap(), b"replacement");
    assert_eq!(fs::read(target.join("tree/nested.bin")).unwrap(), b"nested");
}

#[test]
fn planned_replacement_is_no_confirmation_of_publication_or_removal() {
    for moving in [false, true] {
        let (_root, source, target) = fixture();
        let file = source.join("file.bin");
        fs::write(&file, b"input").unwrap();
        fs::write(target.join("file.bin"), b"existing").unwrap();
        let (result, _, requests) = run_with(
            if moving {
                crate::move_with_conflicts
            } else {
                copy_with_conflicts
            },
            vec![file.clone()],
            target.clone(),
            |_| {
                fs::write(&file, b"changed input").unwrap();
                (ConflictAction::Replace, false)
            },
        );
        assert_eq!(requests, [ConflictKind::File]);
        let summary = result.unwrap();
        let reported = if moving {
            target.clone()
        } else {
            fs::canonicalize(&target).unwrap()
        };
        assert_eq!(summary.replaced_roots, [reported.join("file.bin")]);
        assert_eq!(summary.failures, 1);
        assert_eq!((summary.files_copied, summary.files_moved), (0, 0));
        assert!(summary.destinations.is_empty());
        assert!(summary.moved_pairs.is_empty());
        assert_eq!(fs::read(file).unwrap(), b"changed input");
        assert_eq!(fs::read(target.join("file.bin")).unwrap(), b"existing");
    }
}
