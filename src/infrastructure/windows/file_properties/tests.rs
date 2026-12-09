use super::PropertiesTarget;
use std::path::PathBuf;

#[test]
fn single_file_and_folder_are_classified() {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join("file.txt");
    std::fs::write(&file, b"data").expect("write");
    assert_eq!(
        PropertiesTarget::classify(std::slice::from_ref(&file)),
        Some(PropertiesTarget::File(file.clone()))
    );
    assert_eq!(
        PropertiesTarget::classify(&[dir.path().to_path_buf()]),
        Some(PropertiesTarget::Folder(dir.path().to_path_buf()))
    );
}

#[test]
fn a_junction_is_a_folder_link() {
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
    assert_eq!(
        PropertiesTarget::classify(std::slice::from_ref(&link)),
        Some(PropertiesTarget::Folder(link.clone()))
    );
    let info = super::general::read(&link).expect("general");
    assert!(info.is_dir && info.is_link);
}

#[test]
fn drive_root_is_a_drive() {
    let root = PathBuf::from("C:\\");
    assert_eq!(
        PropertiesTarget::classify(std::slice::from_ref(&root)),
        Some(PropertiesTarget::Drive(root))
    );
}

#[test]
fn virtual_recycle_and_missing_items_use_the_windows_sheet() {
    for path in [
        "::computer::",
        "::recycle_bin::",
        "C:\\$Recycle.Bin\\S-1-5-21\\$R123456.txt",
        "relative\\file.txt",
    ] {
        assert_eq!(PropertiesTarget::classify(&[PathBuf::from(path)]), None);
    }
    let dir = tempfile::tempdir().expect("temp dir");
    assert_eq!(
        PropertiesTarget::classify(&[dir.path().join("missing.txt")]),
        None
    );
    assert_eq!(PropertiesTarget::classify(&[]), None);
}

#[test]
fn several_drives_use_the_windows_sheet() {
    let dir = tempfile::tempdir().expect("temp dir");
    assert_eq!(
        PropertiesTarget::classify(&[PathBuf::from("C:\\"), dir.path().to_path_buf()]),
        None
    );
}

#[test]
fn multi_selection_is_sorted_and_deduplicated() {
    let dir = tempfile::tempdir().expect("temp dir");
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    std::fs::write(&a, b"a").expect("write");
    std::fs::write(&b, b"b").expect("write");
    assert_eq!(
        PropertiesTarget::classify(&[b.clone(), a.clone(), b.clone()]),
        Some(PropertiesTarget::Multi(vec![a.clone(), b.clone()]))
    );
    // The same item twice is a single item.
    assert_eq!(
        PropertiesTarget::classify(&[a.clone(), a.clone()]),
        Some(PropertiesTarget::File(a))
    );
}

#[test]
fn key_ignores_order_and_case() {
    let first =
        PropertiesTarget::Multi(vec![PathBuf::from("C:\\A.txt"), PathBuf::from("C:\\b.txt")]);
    let second =
        PropertiesTarget::Multi(vec![PathBuf::from("C:\\B.TXT"), PathBuf::from("c:\\a.txt")]);
    assert_eq!(first.key(), second.key());
}

#[test]
fn allocation_is_whole_clusters_and_shrinks_when_compressed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let plain = dir.path().join("plain.bin");
    let packed = dir.path().join("packed.bin");
    std::fs::write(&plain, vec![b'a'; 100_000]).expect("write");
    std::fs::write(&packed, vec![b'a'; 100_000]).expect("write");
    let allocated = |path: &std::path::Path| {
        super::general::read(path)
            .expect("general")
            .allocated
            .expect("allocated")
    };
    assert!(allocated(&plain) >= 100_000);
    let compacted = std::process::Command::new("compact")
        .args(["/c", "/q"])
        .arg(&packed)
        .output()
        .expect("compact");
    if compacted.status.success() {
        assert!(allocated(&packed) < 100_000);
    }
    assert!(super::general::read(dir.path())
        .expect("folder")
        .allocated
        .is_none());
}
