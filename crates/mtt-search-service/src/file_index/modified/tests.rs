use super::*;

/// Root (5) > `folder` (10) > `nested` (11) > `file.bin` (20).
fn tree() -> VolumeIndex {
    let mut index = VolumeIndex::empty('C');
    assert!(index.insert_record(5, "", 5, true, false));
    assert!(index.insert_record(10, "folder", 5, true, false));
    assert!(index.insert_record(11, "nested", 10, true, false));
    assert!(index.insert_record(20, "file.bin", 11, false, false));
    index.dir_modified_at.clear();
    index
}

#[test]
fn a_change_marks_the_folder_and_every_ancestor() {
    let mut index = tree();
    let now = Instant::now();
    index.mark_modified(11, now);
    for dir in [11, 10, 5] {
        assert_eq!(index.dir_modified_at.get(&dir), Some(&now), "{dir}");
    }
    assert_eq!(index.dir_modified_at.len(), 3);
}

#[test]
fn a_batch_stops_at_the_first_ancestor_it_already_marked() {
    let mut index = tree();
    let earlier = Instant::now();
    index.mark_modified(11, earlier);
    let now = earlier + std::time::Duration::from_secs(1);
    index.dir_modified_at.insert(10, now);
    index.mark_modified(11, now);
    assert_eq!(index.dir_modified_at.get(&11), Some(&now));
    // Not re-walked: the batch marked folder 10 already.
    assert_eq!(index.dir_modified_at.get(&5), Some(&earlier));
}

#[test]
fn the_folder_is_marked_even_when_no_record_is_left() {
    let mut index = VolumeIndex::empty('C');
    let now = Instant::now();
    index.mark_modified(10, now);
    assert_eq!(index.dir_modified_at.get(&10), Some(&now));
}

#[test]
fn malformed_parent_cycles_terminate() {
    let mut index = VolumeIndex::empty('C');
    assert!(index.insert_record(10, "folder", 11, true, false));
    assert!(index.insert_record(11, "nested", 10, true, false));
    index.dir_modified_at.clear();
    index.mark_modified(10, Instant::now());
    assert_eq!(index.dir_modified_at.len(), 2);
}
