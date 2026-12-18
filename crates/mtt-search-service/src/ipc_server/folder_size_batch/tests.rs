use super::*;
use crate::access_scope::RestrictedDirs;
use crate::file_index::FileMetrics;
use std::collections::HashSet;
use std::sync::Arc;

fn set_size(index: &mut VolumeIndex, frn: u64, size: u64) {
    let metrics = FileMetrics {
        logical_size: size,
        allocated_size: size,
    };
    assert!(index.update_file_metrics(frn, metrics, std::time::Instant::now()));
}

fn sample() -> VolumeIndex {
    let mut index = VolumeIndex::empty('C');
    index.volume_serial = 1;
    index.state = IndexState::Ready;
    index.sizes_loaded = true;
    for (id, parent) in [
        (10, 5),
        (11, 10),
        (12, 10),
        (13, 11),
        (14, 13),
        (15, 5),
        (16, 12),
    ] {
        assert!(index.insert_record(id, &format!("d{id}"), parent, true, false));
        assert!(index.insert_record(id + 100, "file.bin", id, false, false));
        set_size(&mut index, id + 100, id);
    }
    index.warm_totals();
    index
}

fn directory(frn: u64) -> probe::Directory {
    probe::Directory {
        frn,
        serial: 1,
        empty: false,
    }
}

#[test]
fn grouped_summaries_match_individual_queries_with_unrelated_and_nested_denials() {
    let mut index = sample();
    // A file from a restricted directory also has a visible hardlink.
    assert!(index.insert_record(114, "linked.bin", 12, false, false));
    assert!(index.insert_record(17, "d17", 11, true, false));
    assert!(index.insert_record(117, "file.bin", 17, false, false));
    set_size(&mut index, 117, 17);
    for hidden in [
        HashSet::new(),
        HashSet::from([13, 14, 15]),
        HashSet::from([14, 15, 16]),
        HashSet::from([13, 16]),
        HashSet::from([14, 16, 17]),
    ] {
        let hidden = RestrictedDirs::new(hidden);
        let groups = hidden.by_child(&index, 10);
        assert!(groups.for_child(15).is_empty());
        if hidden.contains(&13) {
            assert_eq!(groups.for_child(11), [13]);
        }
        for id in [11, 12] {
            let (bytes, files, folders, _) = index.folder_tree_summary_excluding(id, &hidden);
            assert_eq!(
                measure(&index, 10, &format!("d{id}"), directory(id), Some(&groups)),
                Some(FolderMeasurement {
                    bytes,
                    files,
                    folders
                }),
            );
        }
    }
}

#[test]
fn only_clones_of_the_same_scope_share_the_last_parent() {
    let index = sample();
    let first = RestrictedDirs::new(HashSet::from([14, 15]));
    let second = RestrictedDirs::new(HashSet::from([16]));
    let group = first.by_child(&index, 10);
    assert!(Arc::ptr_eq(&group, &first.clone().by_child(&index, 10)));
    assert_eq!(group.for_child(11), [14]);
    let other = second.by_child(&index, 10);
    assert!(other.for_child(11).is_empty());
    assert_eq!(other.for_child(12), [16]);
    let rebuilt = RestrictedDirs::new(HashSet::from([14, 15]));
    assert!(!Arc::ptr_eq(&group, &rebuilt.by_child(&index, 10)));

    let root = first.by_child(&index, 5);
    assert_eq!(root.for_child(10), [14]);
    assert!(root.for_child(15).is_empty(), "denied directly");
    assert!(!Arc::ptr_eq(&group, &first.by_child(&index, 10)));
    assert_eq!(group.for_child(11), [14], "in-flight batch keeps its view");
}

#[test]
fn file_changes_reuse_the_grouping_but_read_fresh_totals() {
    let mut index = sample();
    let scope = RestrictedDirs::new(HashSet::from([13, 14]));
    let first = scope.by_child(&index, 10);
    assert_eq!(index.child_summary(11, &first), (11, 1, 1, 0));
    for (id, parent) in [(201, 11), (202, 14)] {
        assert!(index.insert_record(id, "more.bin", parent, false, false));
        set_size(&mut index, id, id);
    }
    let next = scope.by_child(&index, 10);
    assert!(Arc::ptr_eq(&first, &next));
    assert_eq!(index.child_summary(11, &next), (212, 2, 1, 0));
}

#[test]
fn moved_repaired_and_reused_directories_cannot_keep_an_old_grouping() {
    let mut index = sample();
    let scope = RestrictedDirs::new(HashSet::from([14]));
    let first = scope.by_child(&index, 10);
    assert_eq!(first.for_child(11), [14]);
    assert!(index.move_record(13, "moved", 12, true, false));
    let moved = scope.by_child(&index, 10);
    assert!(moved.for_child(11).is_empty());
    assert_eq!(moved.for_child(12), [14]);
    index.remove_record(13);
    assert!(scope.by_child(&index, 10).for_child(12).is_empty());
    assert!(index.insert_record(13, "restored", 11, true, false));
    let restored = scope.by_child(&index, 10);
    assert_eq!(restored.for_child(11), [14]);
    index.note_scope_change(14);
    let changed = scope.by_child(&index, 10);
    assert!(!Arc::ptr_eq(&restored, &changed));
    let replaced = sample();
    assert!(!Arc::ptr_eq(&changed, &scope.by_child(&replaced, 10)));
}

#[test]
#[ignore = "synthetic in-memory timing comparison, run separately in release mode"]
fn compare_folder_size_restrictions() {
    use mtt_search_protocol::MAX_FOLDER_SIZE_BATCH;
    use std::time::Instant;

    let mut index = sample();
    let mut rows = Vec::new();
    for id in 1000..2000 {
        let name = format!("folder{id}");
        assert!(index.insert_record(id, &name, 10, true, false));
        assert!(index.insert_record(id + 2000, "file.bin", id, false, false));
        set_size(&mut index, id + 2000, id);
        rows.push((id, format!(r"C:\d10\{name}"), name));
    }
    let hidden: HashSet<_> = (10000..11000).collect();
    for nested in [false, true] {
        for &id in &hidden {
            let parent = if nested { id - 9000 } else { 15 };
            assert!(index.move_record(id, &format!("hidden{id}"), parent, true, false));
            if !nested {
                assert!(index.insert_record(id + 2000, "private.bin", id, false, false));
                set_size(&mut index, id + 2000, 40);
            }
        }
        index.warm_totals();
        let run_batches = |reuse: bool| {
            // Include the first grouping in each run of 32 batches.
            let scope = RestrictedDirs::new(hidden.clone());
            let start = Instant::now();
            for group in rows.chunks(MAX_FOLDER_SIZE_BATCH) {
                let parent = index.resolve_path_to_frn(r"C:\d10").unwrap();
                let branches = if reuse {
                    scope.by_child(&index, parent)
                } else {
                    Arc::new(index.exclusions_by_child(parent, &scope))
                };
                for (id, _, name) in group {
                    let size =
                        measure(&index, parent, name, directory(*id), Some(&branches)).unwrap();
                    assert_eq!(
                        (size.bytes, size.files, size.folders),
                        (*id, 1, u64::from(nested))
                    );
                }
            }
            start.elapsed()
        };
        let mut singles = Vec::new();
        let mut batches = Vec::new();
        let mut cached = Vec::new();
        for _ in 0..7 {
            let start = Instant::now();
            for (id, path, _) in &rows {
                let frn = index.resolve_path_to_frn(path).unwrap();
                assert_eq!(index.folder_tree_summary_excluding(frn, &hidden).0, *id);
            }
            singles.push(start.elapsed());
            batches.push(run_batches(false));
            cached.push(run_batches(true));
        }
        singles.sort();
        batches.sort();
        cached.sort();
        println!(
            "Index median for 1000 folders, 1000 exclusions (nested={nested}): single={:?} batch={:?} cached={:?}",
            singles[3], batches[3], cached[3]
        );
    }
}

#[test]
fn inconsistent_identity_and_suspicious_zero_require_single_lookup() {
    let mut index = sample();
    assert!(measure(&index, 10, "d11", directory(12), None).is_none());
    assert!(measure(&index, 5, "d11", directory(11), None).is_none());
    let mut other = directory(11);
    other.serial = 2;
    assert!(measure(&index, 10, "d11", other, None).is_none());
    index.reparse_points.insert(11);
    assert!(measure(&index, 10, "d11", directory(11), None).is_none());
    set_size(&mut index, 116, 0);
    assert!(measure(&index, 12, "d16", directory(16), None).is_none());
}

#[test]
fn live_empty_overrides_nonempty_index_and_pending_journal_is_rejected() {
    let mut index = sample();
    let mut live = directory(11);
    live.empty = true;
    assert_eq!(
        measure(&index, 10, "d11", live, None),
        Some(FolderMeasurement {
            bytes: 0,
            files: 0,
            folders: 0
        })
    );
    index.journal_refresh_in_progress = true;
    assert_eq!(ready(&index), Err("Index refresh pending"));
}
