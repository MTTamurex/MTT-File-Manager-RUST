use std::collections::HashSet;

use super::super::{FileMetrics, VolumeIndex};
use crate::mft_reader::FileLink;

#[path = "totals_tests/benchmark.rs"]
mod benchmark;
#[path = "totals_tests/incremental.rs"]
mod incremental;

const ROOT: u64 = 5;

type Change = Box<dyn Fn(&mut VolumeIndex)>;

/// The full walk the cache replaces: the reference every cached answer must
/// match.
fn walk(index: &VolumeIndex, dir_frn: u64, skip: &HashSet<u64>) -> (u64, u64, u64, u64) {
    let (mut size, mut files, mut folders, mut zero) = (0u64, 0u64, 0u64, 0u64);
    let mut stack = vec![dir_frn];
    let mut visited = HashSet::new();
    while let Some(frn) = stack.pop() {
        if !visited.insert(frn) {
            continue;
        }
        let Some(children) = index.children.get(frn) else {
            continue;
        };
        for &child in children {
            let Some(record) = index.records.get(&child) else {
                continue;
            };
            let primary = child != frn
                && VolumeIndex::normalized_parent_bucket(child, record.parent_ref) == frn;
            if record.is_dir() {
                if primary {
                    folders += 1;
                    if !skip.contains(&child) {
                        stack.push(child);
                    }
                }
            } else if primary || index.has_extra_hardlink_name(child, frn) {
                size += record.size;
                files += 1;
                zero += u64::from(record.size == 0);
            }
        }
    }
    (size, files, folders, zero)
}

fn dirs(index: &VolumeIndex) -> Vec<u64> {
    index
        .records
        .iter()
        .filter(|(_, record)| record.is_dir())
        .map(|(&frn, _)| frn)
        .collect()
}

fn assert_matches_walk(index: &VolumeIndex, step: &str) {
    let none = HashSet::new();
    for dir in dirs(index) {
        assert_eq!(
            index.folder_tree_summary(dir),
            walk(index, dir, &none),
            "dir {dir} after {step}"
        );
    }
}

fn set_size(index: &mut VolumeIndex, frn: u64, size: u64) {
    index.update_file_metrics(
        frn,
        FileMetrics {
            logical_size: size,
            allocated_size: size,
        },
        std::time::Instant::now(),
    );
}

/// root ── a ── b ── c        files under every directory
///      └─ d ── e
fn sample() -> VolumeIndex {
    let mut index = VolumeIndex::empty('C');
    assert!(index.insert_record(ROOT, "", ROOT, true, false));
    for (frn, parent) in [(10, ROOT), (11, 10), (12, 11), (13, ROOT), (14, 13)] {
        assert!(index.insert_record(frn, &format!("d{frn}"), parent, true, false));
    }
    for (frn, parent, size) in [
        (100, ROOT, 1),
        (101, 10, 2),
        (102, 11, 4),
        (103, 12, 8),
        (104, 12, 0),
        (105, 13, 16),
        (106, 14, 32),
    ] {
        assert!(index.insert_record(frn, &format!("f{frn}"), parent, false, false));
        set_size(&mut index, frn, size);
    }
    index
}

#[test]
fn cached_totals_follow_every_kind_of_change() {
    let mut index = sample();
    index.warm_totals();
    assert_matches_walk(&index, "warm");
    assert!(index.subtree_totals.get().is_some());

    let mut steps: Vec<(&str, Change)> = vec![
        ("size change", Box::new(|i| set_size(i, 103, 100))),
        (
            "new file",
            Box::new(|i| assert!(i.insert_record(107, "f107", 12, false, false))),
        ),
        ("file removed", Box::new(|i| i.remove_record(102))),
        (
            "file moved",
            Box::new(|i| assert!(i.move_record(106, "f106", 11, false, false))),
        ),
        (
            "directory moved",
            Box::new(|i| assert!(i.move_record(11, "d11", 14, true, false))),
        ),
        (
            "hardlink added",
            Box::new(|i| assert!(i.insert_record(101, "f101", 13, false, false))),
        ),
        (
            "hardlinks replaced",
            Box::new(|i| {
                i.set_file_links(
                    101,
                    &[
                        FileLink {
                            parent_frn: 12,
                            name: "f101".into(),
                        },
                        FileLink {
                            parent_frn: 14,
                            name: "f101b".into(),
                        },
                    ],
                );
            }),
        ),
        ("directory removed", Box::new(|i| i.remove_record(14))),
        (
            "directory reused",
            Box::new(|i| assert!(i.insert_record(14, "d14", 10, true, false))),
        ),
    ];
    for (step, change) in steps.drain(..) {
        change(&mut index);
        assert_matches_walk(&index, step);
    }
}

#[test]
fn excluded_directories_subtract_their_contents_only() {
    let index = sample();
    index.warm_totals();
    for excluded in [
        HashSet::from([11]),
        HashSet::from([11, 13]),
        HashSet::from([10, 12]),
        HashSet::from([ROOT]),
    ] {
        for dir in dirs(&index) {
            assert_eq!(
                index.folder_tree_summary_excluding(dir, &excluded),
                walk(&index, dir, &excluded),
                "dir {dir} excluding {excluded:?}"
            );
        }
    }
}

#[test]
fn long_parent_chains_keep_denials_and_update_ancestors() {
    let mut index = VolumeIndex::empty('C');
    let mut parent = ROOT;
    for frn in 10..=4110 {
        assert!(index.insert_record(frn, "d", parent, true, false));
        parent = frn;
    }
    assert!(index.insert_record(5000, "file.bin", parent, false, false));
    set_size(&mut index, 5000, 91);
    index.warm_totals();
    let hidden = HashSet::from([parent]);
    let branches = index.exclusions_by_child(ROOT, &hidden);
    let expected = walk(&index, 10, &hidden);
    assert_eq!(index.child_summary(10, &branches), expected);
    assert_eq!(index.folder_tree_summary_excluding(10, &hidden), expected);
    index.dir_modified_at.clear();
    set_size(&mut index, 5000, 37);
    assert_eq!(index.folder_tree_summary(10).0, 37);
    assert!(index.dir_modified_at.contains_key(&10));
    assert_eq!(index.child_summary(10, &branches), expected);
}

#[test]
fn estimating_permission_work_never_builds_cold_totals() {
    let index = sample();
    assert_eq!(index.cached_subfolder_count(10), None);
    assert!(index.subtree_totals.get().is_none());
    index.warm_totals();
    assert_eq!(index.cached_subfolder_count(10), Some(2));
    assert_eq!(index.cached_subfolder_count(12), Some(0));
}

#[test]
fn a_parent_cycle_counts_as_a_folder_without_contents() {
    let mut index = sample();
    // 10 moved below its own descendant 12: unreachable from the root.
    assert!(index.move_record(10, "d10", 12, true, false));
    index.warm_totals();
    assert_eq!(index.cached_subfolder_count(10), None);
    assert_matches_walk(&index, "cycle");
}

#[test]
fn rebuilding_children_drops_cached_totals() {
    let mut index = sample();
    index.warm_totals();
    index.records.get_mut(&106).unwrap().size = 999;
    index.rebuild_children();
    assert_matches_walk(&index, "rebuild");
}
