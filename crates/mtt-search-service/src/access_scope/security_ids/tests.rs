use super::*;

#[test]
fn queue_is_seeded_only_with_directories_lacking_an_id() {
    let mut index = VolumeIndex::empty('C');
    assert!(index.insert_record(5, "", 5, true, false));
    assert!(index.insert_record(10, "restored", 5, true, false));
    assert!(index.insert_record(11, "new", 5, true, false));
    assert!(index.insert_record(20, "file.txt", 10, false, false));
    index.dir_security_ids.extend([(5, 1), (10, 2)]);
    let handle = crate::volume_indices::handle_from(index);

    let volume = IndexedVolume::of(&handle.read());
    assert_eq!(take_batch(&handle, &volume, true), vec![11]);
    assert!(take_batch(&handle, &volume, true).is_empty());
}

#[test]
fn stale_fill_cannot_consume_a_replacement_index_queue() {
    let mut index = VolumeIndex::empty('C');
    index.volume_id = r"\\?\Volume{abcdef01-2345-6789-abcd-ef0123456789}\".into();
    let volume = IndexedVolume::of(&index);
    assert_eq!(
        volume.device_path(),
        Some(index.volume_id.trim_end_matches('\\'))
    );
    index.clear();
    index.pending_security_ids.insert(10);
    let handle = crate::volume_indices::handle_from(index);
    assert!(take_batch(&handle, &volume, true).is_empty());
    assert_eq!(handle.read().pending_security_ids, HashSet::from([10]));
}

#[test]
fn progress_counts_directories_taken_from_the_queue() {
    let mut index = VolumeIndex::empty('C');
    assert!(index.insert_record(5, "", 5, true, false));
    for frn in 100..100 + BATCH as u64 + 10 {
        assert!(index.insert_record(frn, &format!("d{frn}"), 5, true, false));
    }
    seed(&mut index);
    let total = BATCH as u64 + 11;
    assert_eq!(progress(&index), None, "background queues are not reported");
    index.security_ids_queued = total as usize;
    index.security_ids_filling = true;
    assert_eq!(progress(&index), Some((0, total)));
    let handle = crate::volume_indices::handle_from(index);

    let volume = IndexedVolume::of(&handle.read());
    assert_eq!(take_batch(&handle, &volume, true).len(), BATCH);
    assert_eq!(progress(&handle.read()), Some((BATCH as u64, total)));
    assert_eq!(take_batch(&handle, &volume, true).len(), 11);
    assert_eq!(progress(&handle.read()), None);
}

#[test]
fn blocking_fill_clears_progress_even_when_reading_fails() {
    // Drive '#' cannot be opened, so the read fails and is deferred.
    let mut index = VolumeIndex::empty('#');
    assert!(index.insert_record(5, "", 5, true, false));
    let handle = crate::volume_indices::handle_from(index);
    assert_eq!(fill_pending('#', &handle, None, true, || false), 0);
    let vol = handle.read();
    assert!(!vol.security_ids_filling);
    assert_eq!(vol.pending_security_ids.len(), 1);
    assert_eq!(progress(&vol), None);
}

fn many_dirs(drive: char) -> VolumeIndexHandle {
    let mut index = VolumeIndex::empty(drive);
    assert!(index.insert_record(5, "", 5, true, false));
    for frn in 100..100 + SEQUENTIAL_MIN as u64 {
        assert!(index.insert_record(frn, &format!("d{frn}"), 5, true, false));
    }
    crate::volume_indices::handle_from(index)
}

#[test]
fn background_fill_leaves_large_queues_to_the_sequential_pass() {
    let handle = many_dirs('#');
    assert_eq!(fill_pending('#', &handle, None, false, || false), 0);
    assert!(
        !handle.read().security_ids_seeded,
        "the blocking fill seeds"
    );
    handle.write().security_ids_seeded = true;
    seed(&mut handle.write());
    assert_eq!(fill_pending('#', &handle, None, false, || false), 0);
}

#[test]
fn failed_sequential_pass_falls_back_and_clears_progress() {
    // Drive '#' cannot be opened: both the pass and the batches fail.
    let handle = many_dirs('#');
    assert_eq!(fill_pending('#', &handle, None, true, || false), 0);
    let vol = handle.read();
    assert!(!vol.security_ids_filling);
    assert_eq!(vol.security_ids_scan, None);
    assert_eq!(vol.pending_security_ids.len(), SEQUENTIAL_MIN + 1);
    assert_eq!(progress(&vol), None);
}

#[test]
fn ids_of_requeued_or_deleted_directories_are_not_stored() {
    let mut index = VolumeIndex::empty('C');
    assert!(index.insert_record(5, "", 5, true, false));
    assert!(index.insert_record(10, "read", 5, true, false));
    assert!(index.insert_record(11, "changed", 5, true, false));
    assert!(index.insert_record(20, "file.txt", 5, false, false));
    // Security of 11 changed while it was being read.
    index.pending_security_ids.insert(11);

    let stored = store_read_ids(&mut index, [(10, 1), (11, 2), (12, 3), (20, 4)]);

    assert_eq!(stored, 1);
    assert_eq!(index.dir_security_ids, HashMap::from([(10, 1)]));
    assert!(index.pending_security_ids.contains(&11));
}
