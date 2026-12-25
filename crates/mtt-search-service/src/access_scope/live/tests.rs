use super::*;
use std::os::windows::fs::OpenOptionsExt;
use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES};

#[test]
fn cloud_directories_are_distinct_from_links_and_unknown_filters() {
    for variant in 0..=15 {
        assert_eq!(is_link_tag(0x9000_001a | (variant << 12)), Some(false));
    }
    assert_eq!(is_link_tag(0x8000_0021), Some(false));
    assert_eq!(is_link_tag(0xa000_0003), Some(true));
    assert_eq!(is_link_tag(0xa000_000c), Some(true));
    assert_eq!(is_link_tag(0x8000_0000), None);
}

fn volume(path: &str, serial: u32) -> IndexedVolume {
    IndexedVolume {
        drive: path.chars().next().unwrap(),
        serial,
        root: IndexedVolume::test_root(path),
        journal_id: 1,
        generation: 1,
    }
}

#[test]
fn only_the_expected_live_directory_can_be_authorized() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap();
    let file = File::options()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(dir.path())
        .unwrap();
    let id = DirectoryIdentity::read(&file).unwrap();
    let frn = id.file_id & FRN_MASK;
    let indexed = volume(path, id.serial);
    assert_eq!(indexed.can_list(path, frn), Some(true));
    assert_eq!(indexed.can_list(path, frn ^ 1), None);
    assert_eq!(volume(path, id.serial ^ 1).can_list(path, frn), None);
    let missing = dir.path().join("missing");
    assert_eq!(indexed.can_list(missing.to_str().unwrap(), frn), None);
    let mut invalid = indexed;
    for root in ["", r"\\?\Volume{invalid}\"] {
        invalid.root = root.into();
        assert_eq!(invalid.can_list(path, frn), None);
    }
}

#[test]
fn a_walker_reference_requires_the_opened_path_on_the_indexed_volume() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap();
    let file = File::options()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .unwrap();
    let id = DirectoryIdentity::read(&file).unwrap();
    let mut indexed = volume(path, id.serial);
    indexed.journal_id = 0;
    let synthetic = (id.file_id & FRN_MASK) ^ 1;
    assert_eq!(indexed.can_list(path, synthetic), Some(true));
    assert_eq!(
        indexed.can_list(&format!("{path}\\"), synthetic),
        Some(true)
    );
    assert!(!matches_opened_path(&file, &indexed.root, "different"));
    assert_eq!(indexed.can_list(&format!("{path}\\.."), synthetic), None);
    indexed.root.clear();
    assert_eq!(indexed.can_list(path, synthetic), None);
}

#[test]
fn volume_root_and_long_unicode_paths_keep_their_exact_opened_name() {
    let dir = tempfile::tempdir().unwrap();
    let name = dir.path().to_str().unwrap();
    let mut indexed = volume(name, 0);
    let root = &name[..3];
    let file = indexed.open_path(root, 0).unwrap();
    indexed.serial = DirectoryIdentity::read(&file).unwrap().serial;
    let mut path = dir.path().to_owned();
    for _ in 0..6 {
        path.push("資料 Ü ".repeat(16).trim_end());
    }
    std::fs::create_dir_all(&path).unwrap();
    let path = path.to_str().unwrap();
    assert!(path.encode_utf16().count() > 512);
    let file = indexed.open_path(path, FILE_LIST_DIRECTORY.0).unwrap();
    let id = DirectoryIdentity::read(&file).unwrap();
    assert_eq!(indexed.can_list(path, id.file_id & FRN_MASK), Some(true));
    assert!(indexed.open_path(&format!("{name}\\.\\folder"), 0).is_err());
    assert!(indexed.open_path(&format!("{name}:stream"), 0).is_err());
    assert!(indexed
        .open_path(&format!("{root}{}", "x".repeat(32768)), 0)
        .is_err());
}

#[test]
fn sharing_error_denies_until_the_directory_can_be_checked_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap();
    let lock = File::options()
        .access_mode(FILE_LIST_DIRECTORY.0 | FILE_READ_ATTRIBUTES.0)
        .share_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(dir.path())
        .unwrap();
    let id = DirectoryIdentity::read(&lock).unwrap();
    let frn = id.file_id & FRN_MASK;
    let indexed = volume(path, id.serial);
    assert_eq!(indexed.can_list(path, frn), None);
    drop(lock);
    assert_eq!(indexed.can_list(path, frn), Some(true));
}
