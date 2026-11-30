use super::*;
use crate::index_db::binary;

fn sample(drive: char) -> VolumeIndex {
    crate::index_db::init_data_dir_for_tests();
    let mut index = VolumeIndex::empty(drive);
    index.volume_serial = 0x1234;
    index.journal_id = 9;
    index.last_usn = 500;
    index.sizes_loaded = true;
    assert!(index.insert_record(5, "", 5, true, false));
    assert!(index.insert_record(10, "dir", 5, true, false));
    assert!(index.insert_record(11, "other", 5, true, false));
    assert!(index.insert_record(20, "file.txt", 10, false, false));
    index.dir_security_ids.extend([(5, 0x100), (10, 0x101)]);
    index
}

#[test]
fn snapshot_load_restores_saved_security_ids() {
    let index = sample('K');
    binary::save(&index).unwrap();

    let (loaded, _) = binary::load('K').unwrap().unwrap();
    assert_eq!(loaded.dir_security_ids, index.dir_security_ids);
}

#[test]
fn ids_saved_with_another_checkpoint_are_ignored() {
    let mut index = sample('M');
    binary::save(&index).unwrap();
    // A later snapshot whose id file was not written (failed save).
    index.last_usn = 900;
    save(&index).unwrap();
    index.last_usn = 500;
    index.journal_id = 10;
    binary::save(&index).unwrap();
    index.journal_id = 9;
    save(&index).unwrap();

    let (loaded, _) = binary::load('M').unwrap().unwrap();
    assert!(loaded.dir_security_ids.is_empty());
}

#[test]
fn tampered_ids_are_rejected() {
    let index = sample('P');
    binary::save(&index).unwrap();
    let path = path('P');
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[HEADER_SIZE + 8] ^= 1;
    std::fs::write(&path, bytes).unwrap();

    let (mut loaded, _) = binary::load('P').unwrap().unwrap();
    assert!(loaded.dir_security_ids.is_empty());
    assert!(restore(&mut loaded).is_err());
}
