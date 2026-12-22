//! A selected junction or symbolic link is operated on as the link itself.
//! Resolving it to its target would recycle, delete, rename or move the real
//! folder when the user acted on the link.
//!
//! Every link and target here lives in the test's own temp folder. Recycle and
//! permanent delete are not run end to end (they show confirmation UI and use
//! the user's Recycle Bin); they hand `sanitize_operation_paths` output to the
//! Shell unchanged, which the first test covers.

use super::handlers::{handle_copy, handle_move, handle_rename};
use super::{
    native_copy, native_move, sanitize_operation_path, sanitize_operation_paths,
    FileOperationRequest, SendHwnd,
};
use crate::infrastructure::copy_engine::CopyRuntime;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use windows::Win32::Foundation::HWND;

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

struct Fixture {
    _root: tempfile::TempDir,
    /// The temp folder as validation spells it (long names, no `\\?\`).
    folder: PathBuf,
    target: PathBuf,
    link: PathBuf,
    destination: PathBuf,
}

/// `<temp>\target\child.txt`, the junction `<temp>\link` to it and an empty
/// `<temp>\destination` folder.
fn junction_fixture() -> Fixture {
    let root = tempfile::tempdir().expect("temp dir");
    let target = root.path().join("target");
    let link = root.path().join("link");
    let destination = root.path().join("destination");
    std::fs::create_dir(&target).expect("target");
    std::fs::write(target.join("child.txt"), b"child").expect("child");
    std::fs::create_dir(&destination).expect("destination");
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&target)
        .output()
        .expect("mklink");
    assert!(made.status.success(), "junction not created");
    let folder = sanitize_operation_path(root.path()).expect("temp folder");
    Fixture {
        _root: root,
        folder,
        target,
        link,
        destination,
    }
}

fn is_reparse_point(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
}

fn assert_target_untouched(fixture: &Fixture) {
    assert!(!is_reparse_point(&fixture.target));
    assert_eq!(
        std::fs::read(fixture.target.join("child.txt")).expect("target child"),
        b"child"
    );
}

#[test]
fn a_selected_junction_stays_the_operated_path() {
    let fixture = junction_fixture();
    let expected = fixture.folder.join("link");

    assert_eq!(sanitize_operation_path(&fixture.link).unwrap(), expected);
    assert_eq!(
        sanitize_operation_paths(std::slice::from_ref(&fixture.link)).unwrap(),
        vec![expected]
    );
    // An item reached through a junction is still that same item.
    let child = sanitize_operation_path(&fixture.link.join("child.txt")).unwrap();
    assert_eq!(std::fs::read(child).unwrap(), b"child");
}

#[test]
fn a_selected_file_symlink_stays_the_operated_path() {
    let root = tempfile::tempdir().expect("temp dir");
    let target = root.path().join("target.txt");
    let link = root.path().join("link.txt");
    std::fs::write(&target, b"target").expect("target");
    match std::os::windows::fs::symlink_file(&target, &link) {
        Ok(()) => {}
        // Creating symbolic links needs Developer Mode or elevation.
        Err(error) if error.raw_os_error() == Some(1314) => return,
        Err(error) => panic!("unexpected symlink creation failure: {error}"),
    }
    let folder = sanitize_operation_path(root.path()).unwrap();

    assert_eq!(
        sanitize_operation_path(&link).unwrap(),
        folder.join("link.txt")
    );
}

#[test]
fn rename_renames_the_junction_not_its_target() {
    let fixture = junction_fixture();
    let (sender, receiver) = mpsc::channel();

    handle_rename(
        fixture.link.clone(),
        "renamed".to_string(),
        SendHwnd(HWND::default()),
        &sender,
    );

    assert!(receiver.try_iter().count() > 0);
    assert!(!fixture.link.exists());
    assert!(is_reparse_point(&fixture.folder.join("renamed")));
    assert_target_untouched(&fixture);
}

#[test]
fn shell_move_moves_the_junction_not_its_target() {
    let fixture = junction_fixture();
    let (sender, _receiver) = mpsc::channel();
    let (archive_sender, _archive_receiver) = mpsc::channel();

    handle_move(
        fixture.link.clone(),
        fixture.destination.clone(),
        SendHwnd(HWND::default()),
        &sender,
        &archive_sender,
    );

    assert!(!fixture.destination.join("target").exists());
    assert!(is_reparse_point(&fixture.destination.join("link")));
    assert_target_untouched(&fixture);
}

#[test]
fn shell_copy_names_the_copy_after_the_junction() {
    let fixture = junction_fixture();
    let (sender, _receiver) = mpsc::channel();
    let (archive_sender, _archive_receiver) = mpsc::channel();

    handle_copy(
        fixture.link.clone(),
        fixture.destination.clone(),
        SendHwnd(HWND::default()),
        &sender,
        &archive_sender,
    );

    assert!(!fixture.destination.join("target").exists());
    assert!(fixture.destination.join("link").exists());
    assert!(is_reparse_point(&fixture.link));
    assert_target_untouched(&fixture);
}

fn enabled_runtime() -> Arc<CopyRuntime> {
    let runtime = Arc::new(CopyRuntime::default());
    runtime.enabled.store(true, Ordering::Relaxed);
    runtime
}

/// The engine refuses links, so a selected junction goes to the Shell, which
/// moves or copies the link itself (tested above).
#[test]
fn native_engine_leaves_a_selected_junction_to_the_shell() {
    let fixture = junction_fixture();
    let runtime = enabled_runtime();
    let (sender, receiver) = mpsc::channel();
    let paths = vec![fixture.link.clone()];
    let destination = fixture.destination.clone();

    assert!(!native_move::try_handle(
        &FileOperationRequest::move_batch(paths.clone(), destination.clone(), HWND::default()),
        &sender,
        &runtime
    ));
    assert!(native_copy::try_handle(
        &FileOperationRequest::copy_batch(paths, destination, HWND::default()),
        &sender,
        &runtime
    )
    .is_none());

    assert!(receiver.try_recv().is_err());
    assert!(runtime.jobs().is_empty());
    assert!(std::fs::read_dir(&fixture.destination)
        .unwrap()
        .next()
        .is_none());
    assert!(is_reparse_point(&fixture.link));
    assert_target_untouched(&fixture);
}

/// A file at `<temp>\file.txt` to transfer into the junction.
fn source_file(fixture: &Fixture) -> PathBuf {
    let file = fixture.folder.join("file.txt");
    std::fs::write(&file, b"file").expect("file");
    file
}

#[test]
fn native_copy_into_a_junction_lands_in_its_target() {
    let fixture = junction_fixture();
    let file = source_file(&fixture);
    let runtime = enabled_runtime();
    let (sender, _receiver) = mpsc::channel();
    let request =
        FileOperationRequest::copy_batch(vec![file], fixture.link.clone(), HWND::default());

    assert!(native_copy::try_handle(&request, &sender, &runtime).is_some());

    assert_eq!(
        std::fs::read(fixture.target.join("file.txt")).unwrap(),
        b"file"
    );
}

#[test]
fn native_move_into_a_junction_lands_in_its_target() {
    let fixture = junction_fixture();
    let file = source_file(&fixture);
    let runtime = enabled_runtime();
    let (sender, _receiver) = mpsc::channel();
    let request =
        FileOperationRequest::move_batch(vec![file.clone()], fixture.link.clone(), HWND::default());

    assert!(native_move::try_handle(&request, &sender, &runtime));

    assert!(!file.exists());
    assert_eq!(
        std::fs::read(fixture.target.join("file.txt")).unwrap(),
        b"file"
    );
}

/// Delete handlers give the Shell the path validation returns. Fed the link,
/// a permanent Shell delete removes only the link (the silent variant avoids
/// the confirmation dialog; recycling is not run to keep the bin untouched).
#[test]
fn permanent_shell_delete_of_a_validated_junction_keeps_its_target() {
    let fixture = junction_fixture();
    let link = sanitize_operation_path(&fixture.link).unwrap();

    crate::infrastructure::windows::shell_operations::delete_single_permanently_silent(
        &link,
        HWND::default(),
    )
    .expect("delete link");

    assert!(std::fs::symlink_metadata(&fixture.link).is_err());
    assert_target_untouched(&fixture);
}
