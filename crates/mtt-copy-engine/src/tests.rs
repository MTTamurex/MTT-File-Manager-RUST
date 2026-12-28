use super::*;
use std::fs;

fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let target = root.path().join("target");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&target).unwrap();
    (root, source, target)
}

#[test]
fn copies_tree_and_empty_directories_without_changing_source() {
    let (_root, source, target) = fixture();
    fs::create_dir(source.join("empty")).unwrap();
    fs::write(source.join("file.txt"), b"contents").unwrap();
    fs::write(source.join("empty.txt"), b"").unwrap();
    let progress = Progress::default();
    let summary = copy(std::slice::from_ref(&source), &target, &progress).unwrap();
    assert_eq!(summary.failures, 0);
    assert_eq!(summary.files_copied, 2);
    assert!(!summary.cancelled);
    assert_eq!(
        fs::read(target.join("source/file.txt")).unwrap(),
        b"contents"
    );
    assert_eq!(fs::read(source.join("file.txt")).unwrap(), b"contents");
    assert!(target.join("source/empty").is_dir());
    assert_eq!(progress.directories_created.load(Ordering::Relaxed), 2);
    assert_eq!(progress.total_bytes.load(Ordering::Relaxed), 8);
    assert_eq!(progress.bytes_copied.load(Ordering::Relaxed), 8);
    assert!(progress.active_files().is_empty());
}

#[test]
fn diagnostics_count_inventory_and_measure_preparation() {
    let (_root, source, target) = fixture();
    let nested = source.join("nested");
    fs::create_dir(&nested).unwrap();
    fs::write(source.join("top.bin"), b"top").unwrap();
    fs::write(nested.join("nested.bin"), b"nested").unwrap();

    let progress = Progress::default();
    progress.telemetry.enable_detailed_timings();
    let summary = copy(std::slice::from_ref(&source), &target, &progress).unwrap();

    assert_eq!(summary.failures, 0, "{:?}", summary.first_error);
    assert_eq!(summary.files_copied, 2);
    assert_eq!(
        progress.telemetry.inventory_snapshot(),
        telemetry::InventorySnapshot {
            directories: 2,
            files: 2,
            file_bytes: 9,
        }
    );
    let timings = progress.telemetry.timing_snapshot();
    let preparation = timings.preparation;
    assert_eq!(preparation.count, 1);
    assert!(preparation.total >= preparation.max);
    let pins = progress.telemetry.file_ancestor_pinning();
    assert_eq!(pins.count, 2);
    assert_eq!(pins.count, timings.file_setup.count);
    assert!(pins.total <= timings.file_setup.total);
    assert_eq!(progress.telemetry.move_ancestor_pinning().count, 0);
}

#[test]
fn interactive_inventory_probes_each_source_and_verifies_empty_files() {
    let (root, source, target) = fixture();
    let selected = root.path().join("selected.bin");
    fs::write(&selected, b"root").unwrap();
    fs::create_dir(source.join("nested")).unwrap();
    fs::write(source.join("nested/empty.bin"), b"").unwrap();
    for index in 0..32 {
        fs::write(source.join(format!("{index}.bin")), [index]).unwrap();
    }
    let progress = Progress::default();
    progress.verify.store(true, Ordering::Relaxed);
    progress.telemetry.enable_detailed_timings();
    plan::SOURCE_LOOKUPS.set(0);
    let summary = copy_with_conflicts(&[source, selected], &target, &progress).unwrap();
    assert_eq!(summary.failures, 0);
    assert_eq!(summary.files_copied, 34);
    assert_eq!(progress.bytes_verified.load(Ordering::Relaxed), 36);
    assert_eq!(progress.telemetry.inventory_snapshot().files, 34);
    assert_eq!(fs::read(target.join("selected.bin")).unwrap(), b"root");
    assert!(fs::read(target.join("source/nested/empty.bin"))
        .unwrap()
        .is_empty());
    // One preflight symlink_metadata per file and directory without conflicts.
    // This includes all 33 descendant files, even on Windows.
    assert_eq!(plan::SOURCE_LOOKUPS.get(), 34 + 2);
}

#[cfg(windows)]
#[test]
fn move_inventory_keeps_path_checks_and_source_identities_for_descendants() {
    let (_root, source, target) = fixture();
    fs::write(source.join("file.bin"), b"data").unwrap();
    plan::SOURCE_LOOKUPS.set(0);
    let plan = plan::build_move(&[source], &target, &Progress::default()).unwrap();
    assert_eq!(plan::SOURCE_LOOKUPS.get(), 2);
    assert_eq!(plan.move_directories.len(), 1);
    assert!(plan.files[0].move_source.is_some());
}

#[test]
fn refuses_same_sized_existing_file_without_changing_either_file() {
    let (_root, source, target) = fixture();
    let file = source.join("file.txt");
    fs::write(&file, b"source").unwrap();
    fs::write(target.join("file.txt"), b"target").unwrap();
    let error = copy(std::slice::from_ref(&file), &target, &Progress::default()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(file).unwrap(), b"source");
    assert_eq!(fs::read(target.join("file.txt")).unwrap(), b"target");
}

#[test]
fn existing_directory_is_not_merged() {
    let (_root, source, target) = fixture();
    fs::write(source.join("file.txt"), b"source").unwrap();
    fs::create_dir(target.join("source")).unwrap();
    assert!(copy(&[source], &target, &Progress::default()).is_err());
    assert!(!target.join("source/file.txt").exists());
}

#[test]
fn refuses_recursive_and_self_copy_before_writing() {
    let (_root, source, _target) = fixture();
    let child = source.join("child");
    fs::create_dir(&child).unwrap();
    assert!(copy(std::slice::from_ref(&source), &source, &Progress::default()).is_err());
    assert!(copy(std::slice::from_ref(&source), &child, &Progress::default()).is_err());
    assert!(!child.join("source").exists());
}

#[test]
fn cancellation_during_preflight_writes_nothing() {
    let (_root, source, target) = fixture();
    let progress = Progress::default();
    progress.cancel.store(true, Ordering::Relaxed);
    assert_eq!(
        copy(&[source], &target, &progress).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
    assert_eq!(progress.directories_created.load(Ordering::Relaxed), 0);
    assert!(progress.preflight_failure_path().is_none());
}

#[test]
fn cancellation_keeps_only_successfully_created_directories_in_progress() {
    let (_root, source, target) = fixture();
    let progress = Progress::default();
    let plan = plan::build(&[source], &target, &progress).unwrap();
    let directory = &plan.directories[0];
    let mut summary = Summary::default();
    assert!(directories::prepare(
        directory,
        &plan.report,
        &progress,
        &mut summary
    ));
    assert!(!directories::prepare(
        directory,
        &plan.report,
        &progress,
        &mut summary
    ));
    assert_eq!(summary.failures, 1);
    progress.cancel();
    assert!(!directories::prepare(
        directory,
        &plan.report,
        &progress,
        &mut summary
    ));
    assert!(summary.cancelled);
    assert!(directory.destination.is_dir());
    assert_eq!(progress.directories_created.load(Ordering::Relaxed), 1);
    assert_eq!(progress.files_copied.load(Ordering::Relaxed), 0);
}

#[test]
fn duplicate_names_and_missing_sources_write_nothing() {
    let (root, source, target) = fixture();
    let other = root.path().join("other");
    fs::create_dir(&other).unwrap();
    fs::write(source.join("file.txt"), b"one").unwrap();
    fs::write(other.join("file.txt"), b"two").unwrap();
    assert!(copy(
        &[source.join("file.txt"), other.join("file.txt")],
        &target,
        &Progress::default()
    )
    .is_err());
    let missing = other.join("missing.txt");
    let progress = Progress::default();
    assert!(copy(&[source, missing.clone()], &target, &progress).is_err());
    assert_eq!(progress.preflight_failure_path(), Some(missing.as_path()));
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
}

#[test]
fn copies_large_and_unicode_files_and_leaves_no_staging_files() {
    let (_root, source, target) = fixture();
    let file = source.join("unicode-ç-日本.txt");
    let contents = vec![37u8; 2 * 1024 * 1024 + 13];
    fs::write(&file, &contents).unwrap();
    let summary = copy(std::slice::from_ref(&file), &target, &Progress::default()).unwrap();
    assert_eq!(summary.files_copied, 1);
    assert_eq!(
        fs::read(target.join(file.file_name().unwrap())).unwrap(),
        contents
    );
    assert_eq!(fs::read_dir(target).unwrap().count(), 1);
}

#[test]
fn target_appearing_after_preflight_is_never_replaced() {
    let (_root, source, target) = fixture();
    let file = source.join("file.txt");
    fs::write(&file, b"source").unwrap();
    let plan = plan::build(std::slice::from_ref(&file), &target, &Progress::default()).unwrap();
    fs::write(target.join("file.txt"), b"target").unwrap();
    assert!(platform::copy_file(&plan.files[0], &Progress::default()).is_err());
    assert_eq!(fs::read(target.join("file.txt")).unwrap(), b"target");
    assert_eq!(fs::read(file).unwrap(), b"source");
    assert_eq!(fs::read_dir(target).unwrap().count(), 1);
}

#[test]
fn changed_source_is_not_published() {
    let (_root, source, target) = fixture();
    let file = source.join("file.txt");
    fs::write(&file, b"source").unwrap();
    let plan = plan::build(std::slice::from_ref(&file), &target, &Progress::default()).unwrap();
    fs::write(&file, b"changed source").unwrap();
    let progress = Progress::default();
    progress.telemetry.enable_detailed_timings();
    assert!(platform::copy_file(&plan.files[0], &progress).is_err());
    assert_eq!(progress.telemetry.timing_snapshot().file_setup.count, 1);
    assert_eq!(progress.telemetry.file_ancestor_pinning().count, 0);
    assert_eq!(progress.bytes_copied.load(Ordering::Relaxed), 0);
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
}

#[cfg(windows)]
#[test]
fn locked_source_failure_removes_staging_file() {
    use std::os::windows::fs::OpenOptionsExt;
    let (_root, source, target) = fixture();
    let file = source.join("file.txt");
    fs::write(&file, b"contents").unwrap();
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .unwrap();
    let progress = Progress::default();
    let summary = copy(&[file], &target, &progress).unwrap();
    assert_eq!(summary.failures, 1);
    assert_eq!(summary.files_copied, 0);
    assert!(progress.active_files().is_empty());
    assert!(summary.first_error.is_some());
    assert_eq!(progress.bytes_copied.load(Ordering::Relaxed), 0);
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
}

#[cfg(windows)]
#[test]
fn readonly_source_is_copied_and_failed_publication_cleans_staging() {
    let (_root, source, target) = fixture();
    let file = source.join("file.txt");
    fs::write(&file, b"contents").unwrap();
    let mut permissions = fs::metadata(&file).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&file, permissions).unwrap();
    let summary = copy(&[file], &target, &Progress::default()).unwrap();
    assert_eq!(summary.failures, 0);
    assert!(fs::metadata(target.join("file.txt"))
        .unwrap()
        .permissions()
        .readonly());

    let staged = staging::StagingFile::new(&target).unwrap();
    let mut permissions = fs::metadata(staged.path()).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(staged.path(), permissions).unwrap();
    assert!(staged.publish(&target.join("file.txt")).is_err());
    assert_eq!(fs::read_dir(&target).unwrap().count(), 1);
    assert_eq!(fs::read(target.join("file.txt")).unwrap(), b"contents");
}

#[cfg(windows)]
#[test]
fn junction_in_tree_is_rejected_without_writes() {
    let (root, source, target) = fixture();
    let outside = root.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let link = source.join("junction");
    // Directory junctions do not require developer mode/elevation.
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&outside)
        .output()
        .unwrap();
    assert!(output.status.success());
    let progress = Progress::default();
    let expected = fs::canonicalize(&source).unwrap().join("junction");
    let error = copy(&[source], &target, &progress).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    assert_eq!(progress.preflight_failure_path(), Some(expected.as_path()));
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
    fs::remove_dir(link).unwrap();
}
