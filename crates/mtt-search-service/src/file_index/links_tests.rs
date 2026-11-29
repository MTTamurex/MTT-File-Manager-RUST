use crate::file_index::VolumeIndex;
use crate::mft_reader::FileLink;

const ROOT: u64 = 5;

fn link(parent_frn: u64, name: &str) -> FileLink {
    FileLink {
        parent_frn,
        name: name.to_string(),
    }
}

/// Two folders sharing one 42-byte file through a hardlink.
fn shared_file() -> VolumeIndex {
    let mut index = VolumeIndex::empty('C');
    assert!(index.insert_record(10, "first", ROOT, true, false));
    assert!(index.insert_record(11, "second", ROOT, true, false));
    assert!(index.insert_record(20, "shared.bin", 10, false, false));
    index.records.get_mut(&20).unwrap().size = 42;
    assert!(index.insert_record(20, "shared.bin", 11, false, false));
    index
}

#[test]
fn removed_hardlink_name_stops_being_counted() {
    let mut index = shared_file();
    assert_eq!(index.folder_tree_summary(ROOT).0, 84);

    assert!(index.set_file_links(20, &[link(11, "shared.bin")]));

    assert!(!index.hardlink_parents.contains_key(&20));
    assert_eq!(index.folder_tree_summary(10), (0, 0, 0, 0));
    assert_eq!(index.folder_tree_summary(11), (42, 1, 0, 0));
    assert_eq!(index.folder_tree_summary(ROOT), (42, 1, 2, 0));
    assert!(index.pending_additions.contains(&20));
}

#[test]
fn surviving_name_in_another_folder_becomes_primary() {
    let mut index = shared_file();
    // The journal moved the primary to the removed name's folder (11);
    // only the name in folder 10 still exists.
    assert!(index.set_file_links(20, &[link(10, "kept.bin")]));

    let record = index.records.get(&20).unwrap();
    assert_eq!(record.parent_ref, 10);
    assert_eq!(index.names.try_get(record.name_ref()), Some("kept.bin"));
    assert_eq!(index.folder_tree_summary(11), (0, 0, 0, 0));
    assert_eq!(index.folder_tree_summary(10), (42, 1, 0, 0));
}

#[test]
fn new_hardlink_name_is_added() {
    let mut index = VolumeIndex::empty('C');
    assert!(index.insert_record(10, "first", ROOT, true, false));
    assert!(index.insert_record(11, "second", ROOT, true, false));
    assert!(index.insert_record(20, "file.bin", 10, false, false));
    index.records.get_mut(&20).unwrap().size = 7;

    assert!(index.set_file_links(20, &[link(10, "file.bin"), link(11, "copy.bin")]));

    assert_eq!(index.hardlink_parents.get(&20), Some(&vec![11]));
    assert_eq!(index.folder_tree_summary(ROOT), (14, 2, 2, 0));
}

#[test]
fn unchanged_links_report_no_change() {
    let mut index = shared_file();
    let current_primary = index.records.get(&20).unwrap().parent_ref;
    let other = if current_primary == 10 { 11 } else { 10 };
    assert!(!index.set_file_links(
        20,
        &[
            link(current_primary, "shared.bin"),
            link(other, "shared.bin")
        ]
    ));
}

#[test]
fn directories_and_unknown_files_are_ignored() {
    let mut index = shared_file();
    assert!(!index.set_file_links(10, &[link(11, "first")]));
    assert!(!index.set_file_links(99, &[link(10, "missing.bin")]));
    assert!(!index.set_file_links(20, &[]));
}
