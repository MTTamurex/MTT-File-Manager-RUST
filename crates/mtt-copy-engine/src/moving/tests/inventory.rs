use super::*;

#[test]
fn swapped_move_directory_cannot_authorize_moving_the_new_children() {
    check_directory_swap(false);
}

#[test]
fn move_does_not_enumerate_a_junction_installed_during_a_directory_prompt() {
    check_directory_swap(true);
}

#[test]
fn merge_cannot_move_files_into_a_substituted_target_directory() {
    let (root, source, target) = fixture();
    let existing = target.join("source");
    let original = root.path().join("original");
    fs::create_dir(&existing).unwrap();
    fs::write(existing.join("old.bin"), b"existing").unwrap();
    fs::write(source.join("input.bin"), b"input").unwrap();
    let (result, progress) = run(vec![source.clone()], target, |kind| {
        assert_eq!(kind, ConflictKind::Directory);
        fs::rename(&existing, &original).unwrap();
        fs::create_dir(&existing).unwrap();
        ConflictAction::Merge
    });
    assert_eq!(progress.files_moved.load(Ordering::Relaxed), 0);
    assert!(result.is_err());
    assert_eq!(progress.preflight_failure_path(), Some(existing.as_path()));
    assert_eq!(fs::read(source.join("input.bin")).unwrap(), b"input");
    assert_eq!(fs::read(original.join("old.bin")).unwrap(), b"existing");
    assert_eq!(fs::read_dir(existing).unwrap().count(), 0);
}

fn check_directory_swap(junction: bool) {
    for action in [ConflictAction::Merge, ConflictAction::KeepBoth] {
        let (root, source, target) = fixture();
        let original = root.path().join("original");
        let other = root.path().join("other");
        fs::create_dir(&other).unwrap();
        fs::create_dir(target.join("source")).unwrap();
        fs::write(source.join("input.bin"), b"original").unwrap();
        fs::write(other.join("child.bin"), b"unselected").unwrap();
        fs::write(target.join("source/existing.bin"), b"existing").unwrap();

        let (result, progress) = run(vec![source.clone()], target.clone(), |kind| {
            assert_eq!(kind, ConflictKind::Directory);
            fs::rename(&source, &original).unwrap();
            if junction {
                let output = std::process::Command::new("cmd")
                    .args(["/C", "mklink", "/J"])
                    .arg(&source)
                    .arg(&other)
                    .output()
                    .unwrap();
                assert!(output.status.success());
            } else {
                fs::rename(&other, &source).unwrap();
            }
            action
        });

        assert_eq!(
            progress.files_moved.load(Ordering::Relaxed),
            0,
            "{action:?}"
        );
        assert_eq!(
            progress.total_files.load(Ordering::Relaxed),
            0,
            "{action:?}"
        );
        assert!(result.is_err());
        assert_eq!(progress.preflight_failure_path(), Some(source.as_path()));
        assert_eq!(progress.directories_created.load(Ordering::Relaxed), 0);
        assert_eq!(fs::read(original.join("input.bin")).unwrap(), b"original");
        assert_eq!(fs::read(source.join("child.bin")).unwrap(), b"unselected");
        assert_eq!(
            fs::read(target.join("source/existing.bin")).unwrap(),
            b"existing"
        );
        assert_eq!(fs::read_dir(target.join("source")).unwrap().count(), 1);
        assert!(!target.join("source (2)").exists());
    }
}
