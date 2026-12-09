use super::{apply, apply_all, unblock, AttributeChange, Attributes};
use crate::infrastructure::windows::file_properties::general;
use std::sync::atomic::AtomicBool;

#[test]
fn read_only_and_hidden_toggle_and_keep_others() {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join("file.txt");
    std::fs::write(&file, b"data").expect("write");
    let change = AttributeChange {
        read_only: Some(true),
        hidden: Some(true),
        ..AttributeChange::default()
    };
    apply(&file, &change).expect("apply");
    let attributes = Attributes::read(&file).expect("read");
    assert!(attributes.read_only && attributes.hidden);

    apply(
        &file,
        &AttributeChange {
            read_only: Some(false),
            ..AttributeChange::default()
        },
    )
    .expect("apply");
    let attributes = Attributes::read(&file).expect("read");
    assert!(!attributes.read_only && attributes.hidden);
}

#[test]
fn recursive_change_reaches_children() {
    let dir = tempfile::tempdir().expect("temp dir");
    let folder = dir.path().join("folder");
    std::fs::create_dir_all(folder.join("sub")).expect("dirs");
    let child = folder.join("sub").join("file.txt");
    std::fs::write(&child, b"data").expect("write");
    let summary = apply_all(
        std::slice::from_ref(&folder),
        &AttributeChange {
            hidden: Some(true),
            ..AttributeChange::default()
        },
        true,
        &AtomicBool::new(false),
    );
    assert_eq!(summary.failed, 0);
    assert_eq!(summary.changed, 3);
    assert!(Attributes::read(&child).expect("read").hidden);
}

#[test]
fn compression_is_refused_on_a_junction_and_leaves_its_target_alone() {
    let dir = tempfile::tempdir().expect("temp dir");
    let target = dir.path().join("target");
    let link = dir.path().join("link");
    std::fs::create_dir(&target).expect("dir");
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&target)
        .output()
        .expect("mklink");
    assert!(made.status.success());
    let change = AttributeChange {
        compressed: Some(true),
        hidden: Some(true),
        ..AttributeChange::default()
    };
    assert!(apply(&link, &change).is_err());
    assert!(!Attributes::read(&target).expect("read").compressed);
    assert!(!Attributes::read(&link).expect("read").hidden);
}

#[test]
fn unblock_removes_the_downloaded_mark() {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join("download.bin");
    std::fs::write(&file, b"data").expect("write");
    let zone = general::downloaded_mark(&file);
    if std::fs::write(&zone, b"[ZoneTransfer]\r\nZoneId=3\r\n").is_err() {
        // Not NTFS (no alternate data streams): nothing to check.
        return;
    }
    assert!(general::read(&file).expect("general").blocked);
    unblock(&file).expect("unblock");
    assert!(!general::read(&file).expect("general").blocked);
    assert!(!zone.exists());
    // Already unblocked is fine.
    unblock(&file).expect("unblock again");
}

#[test]
fn compression_turns_on_and_off_for_files_and_folders() {
    let dir = tempfile::tempdir().expect("temp dir");
    if !super::VolumeSupport::for_path(dir.path()).compression {
        return;
    }
    let folder = dir.path().join("folder");
    std::fs::create_dir(&folder).expect("folder");
    let file = dir.path().join("file.txt");
    std::fs::write(&file, vec![b'a'; 64 * 1024]).expect("write");
    for path in [&folder, &file] {
        let on = AttributeChange {
            compressed: Some(true),
            ..AttributeChange::default()
        };
        apply(path, &on).expect("compress");
        assert!(Attributes::read(path).expect("read").compressed);
        let off = AttributeChange {
            compressed: Some(false),
            ..AttributeChange::default()
        };
        apply(path, &off).expect("decompress");
        assert!(!Attributes::read(path).expect("read").compressed);
    }
}
