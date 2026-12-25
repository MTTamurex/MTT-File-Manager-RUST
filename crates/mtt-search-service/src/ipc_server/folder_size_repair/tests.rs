use super::*;
use crate::file_index::{FileMetrics, IndexState};
use crate::volume_indices::handle_from;

fn fixture() -> (VolumeIndexHandle, LookupStart) {
    let mut index = VolumeIndex::empty('C');
    index.state = IndexState::Ready;
    index.sizes_loaded = true;
    assert!(index.insert_record(10, "folder", 5, true, false));
    assert!(index.insert_record(11, "restricted", 10, true, false));
    assert!(index.insert_record(20, "file.bin", 10, false, false));
    assert!(index.insert_record(21, "private.bin", 11, false, false));
    index.warm_totals();
    let start = LookupStart::capture(&index);
    (handle_from(index), start)
}

#[test]
fn hidden_files_do_not_use_the_repair_budget_or_supply_fallback_paths() {
    let (handle, start) = fixture();
    let hidden = HashSet::from([11]);
    {
        let mut index = handle.write();
        assert!(index.insert_record(20, "primary.bin", 11, false, false));
        assert_eq!(index.zero_size_candidates(10, Some(&hidden), 1), [20]);
    }
    let result = measure_with(&handle, &start, 10, Some(&hidden), |_, _, candidates| {
        assert_eq!(candidates, [(20, None)]);
        Ok(vec![(20, 15)])
    });
    assert_eq!(result, Ok((15, 1, 1, 0)));
    assert_eq!(handle.read().folder_tree_summary(5), (30, 3, 2, 1));
}

#[test]
fn a_completed_refresh_wins_even_when_the_repair_made_no_changes() {
    for updates in [vec![], vec![(20, 50)]] {
        let (handle, start) = fixture();
        let result = measure_with(&handle, &start, 10, None, |_, _, _| {
            let mut index = handle.try_write().expect("disk reads run unlocked");
            assert!(index.repair_zero_size(20, 77, Instant::now()));
            Ok(updates)
        });
        assert_eq!(result, Ok((77, 2, 1, 1)));
    }
}

#[test]
fn a_discarded_measurement_cannot_restore_a_truncated_or_replaced_file() {
    for replace in [false, true] {
        let (handle, start) = fixture();
        let result = measure_with(&handle, &start, 10, None, |_, _, _| {
            let mut index = handle.write();
            if replace {
                index.remove_record(20);
                assert!(index.insert_record(20, "new.bin", 10, false, false));
                index.last_usn += 1;
            } else {
                let now = Instant::now();
                assert!(index.repair_zero_size(20, 64, now));
                assert!(index.update_file_metrics(20, FileMetrics::default(), now));
            }
            Ok(vec![(20, 64)])
        });
        // The old measurement conflicts with the current zero. Retry only
        // this path so a placeholder cannot be cached as a definitive size.
        assert_eq!(result, Err("Live path validation failed"));
        assert_eq!(handle.read().folder_tree_summary(5), (0, 2, 2, 2));
    }
}

#[test]
fn a_scope_change_during_io_prevents_writes_to_the_shared_index() {
    let (handle, start) = fixture();
    let result = measure_with(&handle, &start, 10, None, |_, _, _| {
        handle.write().note_scope_change(11);
        Ok(vec![(21, 42)])
    });
    assert_eq!(result, Err("Live path validation failed"));
    assert_eq!(handle.read().folder_tree_summary(5), (0, 2, 2, 2));
}

#[test]
fn pending_sizes_are_checked_with_the_summary_after_live_validation() {
    let (handle, start) = fixture();
    {
        let mut index = handle.write();
        assert!(index.repair_zero_size(20, 10, Instant::now()));
        index.pending_size_refresh.insert(21);
    }
    let result = measure_with(&handle, &start, 10, None, |_, _, candidates| {
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].0, 21);
        assert!(candidates[0].1.is_some());
        Ok(vec![(21, 40)])
    });
    assert_eq!(result, Ok((50, 2, 1, 0)));
    assert_eq!(handle.read().folder_tree_summary(5), (50, 2, 2, 0));
}

#[test]
fn path_fallback_requires_the_same_file_and_volume() {
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().set_len(73).unwrap();
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the temporary file stays open for this call.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_file().as_raw_handle()), &mut info) }
        .unwrap();
    let frn = ((u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow)) & FRN_MASK;
    let serial = info.dwVolumeSerialNumber;
    let path = file.path().to_str().unwrap();
    let mut index = VolumeIndex::empty(path.chars().next().unwrap());
    index.volume_id = IndexedVolume::test_root(path);
    let volume = IndexedVolume::of(&index);
    assert_eq!(size_at_path(&volume, path, frn, serial), Some(73));
    assert_eq!(size_at_path(&volume, path, frn ^ 1, serial), None);
    assert_eq!(size_at_path(&volume, path, frn, serial ^ 1), None);
    index.volume_id.clear();
    assert_eq!(
        size_at_path(&IndexedVolume::of(&index), path, frn, serial),
        None
    );
}
