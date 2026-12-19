use super::{copy_items_with_file_op, move_item_with_file_op, move_items_with_file_op};
use std::path::PathBuf;
use windows::Win32::Foundation::HWND;

fn sorted(mut pairs: Vec<(PathBuf, PathBuf)>) -> Vec<(PathBuf, PathBuf)> {
    pairs.sort();
    pairs
}

#[test]
fn a_shell_move_reports_only_the_requested_items_and_where_they_went() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("Source");
    let destination = temp.path().join("Destination");
    let folder = source.join("Folder");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir(&destination).unwrap();
    std::fs::write(folder.join("child.txt"), b"child").unwrap();
    let file = source.join("file.txt");
    std::fs::write(&file, b"file").unwrap();

    let outcome = move_items_with_file_op(
        &[file.clone(), folder.clone()],
        &destination,
        HWND::default(),
    );

    assert!(outcome.succeeded);
    assert_eq!(
        sorted(outcome.transferred),
        sorted(vec![
            (file, destination.join("file.txt")),
            (folder, destination.join("Folder")),
        ])
    );
    assert_eq!(
        std::fs::read(destination.join("Folder").join("child.txt")).unwrap(),
        b"child"
    );
}

#[test]
fn a_single_shell_move_reports_its_item() {
    let temp = tempfile::tempdir().unwrap();
    let destination = temp.path().join("Destination");
    std::fs::create_dir(&destination).unwrap();
    let file = temp.path().join("file.txt");
    std::fs::write(&file, b"file").unwrap();

    let outcome = move_item_with_file_op(&file, &destination, HWND::default());

    assert!(outcome.succeeded);
    assert_eq!(outcome.transferred, [(file, destination.join("file.txt"))]);
}

#[test]
fn a_shell_copy_reports_only_the_requested_items_and_their_copies() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("Source");
    let destination = temp.path().join("Destination");
    let folder = source.join("Folder");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir(&destination).unwrap();
    std::fs::write(folder.join("child.txt"), b"child").unwrap();
    let file = source.join("file.txt");
    std::fs::write(&file, b"file").unwrap();

    let outcome = copy_items_with_file_op(
        &[file.clone(), folder.clone()],
        &destination,
        HWND::default(),
    );

    assert!(outcome.succeeded);
    assert_eq!(
        sorted(outcome.transferred),
        sorted(vec![
            (file.clone(), destination.join("file.txt")),
            (folder, destination.join("Folder")),
        ])
    );
    assert_eq!(std::fs::read(&file).unwrap(), b"file");
}
