use super::*;
use crate::access_scope::{RestrictedDirs, Stamp};
use crate::file_index::{IndexState, VolumeIndex};

fn build_snapshot(
    handle: &VolumeIndexHandle,
    excluded: Option<&HashSet<u64>>,
) -> Result<DiskAnalysisSnapshot, String> {
    let scope = excluded.map_or(ClientScope::Full, |ids| {
        ClientScope::Restricted(RestrictedDirs::new(ids.clone()), Stamp::of(&handle.read()))
    });
    super::build_snapshot(handle, &scope)
}

fn ready_index() -> VolumeIndexHandle {
    let mut index = VolumeIndex::empty('C');
    assert!(index.insert_record(5, "", 5, true, false));
    assert!(index.insert_record(10, "sparse.bin", 5, false, false));
    let record = index.records.get_mut(&10).unwrap();
    record.size = 1 << 40;
    record.allocated_size = 8_192;
    index.state = IndexState::Ready;
    index.sizes_loaded = true;
    crate::volume_indices::handle_from(index)
}

#[test]
fn snapshot_cannot_publish_with_an_older_permission_scope() {
    let handle = ready_index();
    let scope = ClientScope::Restricted(RestrictedDirs::default(), Stamp::of(&handle.read()));
    assert!(super::build_snapshot(&handle, &scope).is_ok());
    handle.write().note_scope_change(ROOT_FRN);
    assert!(
        matches!(super::build_snapshot(&handle, &scope), Err(e) if e == DISK_ANALYSIS_REFRESHING_ERROR)
    );
    assert!(
        matches!(super::build_snapshot(&ready_index(), &scope), Err(e) if e == DISK_ANALYSIS_REFRESHING_ERROR)
    );
}

#[test]
fn snapshot_preserves_logical_and_allocated_sizes() {
    let snapshot = build_snapshot(&ready_index(), None).unwrap();
    let record = snapshot
        .records
        .iter()
        .find(|record| record.frn == 10)
        .unwrap();
    assert_eq!(record.size, 1 << 40);
    assert_eq!(record.allocated_size, 8_192);
}

#[test]
fn snapshot_keeps_reparse_directories_with_indexed_children_traversable() {
    let handle = ready_index();
    {
        let mut index = handle.write();
        assert!(index.insert_record(20, "cloud", 5, true, true));
        assert!(index.insert_record(21, "online.bin", 20, false, false));
        assert!(index.insert_record(30, "junction", 5, true, true));
    }

    let snapshot = build_snapshot(&handle, None).unwrap();
    let cloud = snapshot
        .records
        .iter()
        .find(|record| record.frn == 20)
        .unwrap();
    let junction = snapshot
        .records
        .iter()
        .find(|record| record.frn == 30)
        .unwrap();
    assert!(!cloud.is_reparse);
    assert!(junction.is_reparse);
}

#[test]
fn restricted_directory_is_sent_by_name_and_its_contents_are_totalled() {
    let handle = ready_index();
    {
        let mut index = handle.write();
        assert!(index.insert_record(20, "private", 5, true, false));
        assert!(index.insert_record(21, "inner", 20, true, false));
        assert!(index.insert_record(22, "secret.bin", 21, false, false));
        let record = index.records.get_mut(&22).unwrap();
        record.size = 300;
        record.allocated_size = 4_096;
    }

    let snapshot = build_snapshot(&handle, Some(&HashSet::from([20]))).unwrap();
    let frns: HashSet<u64> = snapshot.records.iter().map(|record| record.frn).collect();
    assert_eq!(frns, HashSet::from([5, 10, 20]));
    assert_eq!(snapshot.restricted.dir_frns, vec![20]);
    assert_eq!(snapshot.restricted.size, 300);
    assert_eq!(snapshot.restricted.allocated_size, 4_096);

    let full = build_snapshot(&handle, None).unwrap();
    assert_eq!(full.records.len(), 5);
    assert_eq!(full.restricted, RestrictedSpace::default());
}

fn set_size(handle: &VolumeIndexHandle, frn: u64, size: u64) {
    let mut index = handle.write();
    let record = index.records.get_mut(&frn).unwrap();
    record.size = size;
    record.allocated_size = size;
}

#[test]
fn orphaned_and_cyclic_directories_stay_hidden() {
    let handle = ready_index();
    {
        let mut index = handle.write();
        assert!(index.insert_record(30, "orphan", 999, true, false));
        assert!(index.insert_record(31, "lost.bin", 30, false, false));
        assert!(index.insert_record(40, "cyc1", 41, true, false));
        assert!(index.insert_record(41, "cyc2", 40, true, false));
        assert!(index.insert_record(42, "loop.bin", 41, false, false));
        assert!(index.insert_record(50, "open", 5, true, false));
        assert!(index.insert_record(51, "shown.bin", 50, false, false));
    }
    set_size(&handle, 31, 7);
    set_size(&handle, 42, 11);
    set_size(&handle, 51, 13);

    let snapshot = build_snapshot(&handle, Some(&HashSet::new())).unwrap();
    let frns: HashSet<u64> = snapshot.records.iter().map(|record| record.frn).collect();
    assert_eq!(frns, HashSet::from([5, 10, 50, 51]));
    assert!(snapshot.restricted.dir_frns.is_empty());
    assert_eq!(snapshot.restricted.size, 18);
}

#[test]
fn nested_restricted_directory_is_listed_once_under_its_open_parent() {
    let handle = ready_index();
    {
        let mut index = handle.write();
        assert!(index.insert_record(20, "outer", 5, true, false));
        assert!(index.insert_record(21, "inner", 20, true, false));
        assert!(index.insert_record(22, "deep", 21, true, false));
        assert!(index.insert_record(23, "deep.bin", 22, false, false));
        assert!(index.insert_record(24, "outer.bin", 20, false, false));
    }
    set_size(&handle, 23, 100);
    set_size(&handle, 24, 1);

    // `deep` sits below `inner`: it is hidden with it, not listed.
    let snapshot = build_snapshot(&handle, Some(&HashSet::from([21, 22]))).unwrap();
    let frns: HashSet<u64> = snapshot.records.iter().map(|record| record.frn).collect();
    assert_eq!(frns, HashSet::from([5, 10, 20, 21, 24]));
    assert_eq!(snapshot.restricted.dir_frns, vec![21]);
    assert_eq!(snapshot.restricted.size, 100);
}

#[test]
fn hardlinked_file_follows_its_primary_parent_only() {
    let handle = ready_index();
    {
        let mut index = handle.write();
        assert!(index.insert_record(20, "private", 5, true, false));
        assert!(index.insert_record(21, "public", 5, true, false));
        // The latest name becomes primary: `private`. The name in
        // `public` stays as an extra parent.
        assert!(index.insert_record(22, "shared.bin", 21, false, false));
        assert!(index.insert_record(22, "shared.bin", 20, false, false));
        assert_eq!(index.records.get(&22).unwrap().parent_ref, 20);
        assert_eq!(index.hardlink_parents.get(&22), Some(&vec![21]));
    }
    set_size(&handle, 22, 42);

    let hidden = build_snapshot(&handle, Some(&HashSet::from([20]))).unwrap();
    assert!(hidden.records.iter().all(|record| record.frn != 22));
    assert_eq!(hidden.restricted.size, 42);

    let open = build_snapshot(&handle, Some(&HashSet::new())).unwrap();
    assert_eq!(open.records.iter().filter(|r| r.frn == 22).count(), 1);
    assert_eq!(open.restricted.size, 0);
}

#[test]
fn restricted_root_sends_only_the_root() {
    let snapshot = build_snapshot(&ready_index(), Some(&HashSet::from([ROOT_FRN]))).unwrap();
    let frns: Vec<u64> = snapshot.records.iter().map(|record| record.frn).collect();
    assert_eq!(frns, vec![ROOT_FRN]);
    assert_eq!(snapshot.restricted.dir_frns, vec![ROOT_FRN]);
    assert_eq!(snapshot.restricted.size, 1 << 40);
}

#[test]
fn snapshot_allows_queued_size_refresh() {
    let handle = ready_index();
    handle.write().pending_size_refresh.insert(10);
    assert!(build_snapshot(&handle, None).is_ok());
}

#[test]
fn snapshot_rejects_size_refresh_in_progress() {
    let handle = ready_index();
    handle.write().size_refresh_in_progress = true;
    assert!(build_snapshot(&handle, None)
        .unwrap_err()
        .contains("being refreshed"));
}

#[test]
fn snapshot_permit_is_non_blocking_and_released_on_drop() {
    let first = try_acquire_snapshot().unwrap();
    assert!(try_acquire_snapshot().is_err());
    drop(first);
    assert!(try_acquire_snapshot().is_ok());
}
