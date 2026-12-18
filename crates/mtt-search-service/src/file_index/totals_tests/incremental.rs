use super::{
    assert_matches_walk, dirs, sample, set_size, walk, FileLink, FileMetrics, HashSet, VolumeIndex,
    ROOT,
};

/// Inspect the maintained values before any query has a chance to repair them.
fn check(index: &VolumeIndex) {
    let totals = index
        .subtree_totals
        .get()
        .expect("still warm after an edit");
    for dir in dirs(index).into_iter().chain([ROOT, 40, 41]) {
        let expected = walk(index, dir, &HashSet::new());
        assert_eq!(totals.get(dir).tuple(), expected, "stored directory {dir}");
        assert_eq!(index.folder_tree_summary(dir), expected);
    }
}

#[test]
fn the_volume_root_does_not_count_itself_as_a_subfolder() {
    let mut index = VolumeIndex::empty('C');
    assert!(index.insert_record(ROOT, ".", ROOT, true, false));
    assert_eq!(index.folder_tree_summary(ROOT), (0, 0, 0, 0));
    assert!(index.insert_record(10, "folder", ROOT, true, false));
    assert_eq!(index.folder_tree_summary(ROOT), (0, 0, 1, 0));
    index.remove_record(ROOT);
    assert_eq!(index.folder_tree_summary(ROOT), (0, 0, 1, 0));
    assert!(index.insert_record(ROOT, ".", 0, true, false));
    assert_eq!(index.folder_tree_summary(ROOT), (0, 0, 1, 0));
    index.rebuild_children();
    assert_eq!(index.folder_tree_summary(ROOT), (0, 0, 1, 0));
}

#[test]
fn a_second_name_preserves_the_original_normalized_root_link() {
    for parent in [0, 20] {
        let mut index = VolumeIndex::empty('C');
        assert!(index.insert_record(10, "folder", ROOT, true, false));
        assert!(index.insert_record(20, "original.bin", parent, false, false));
        set_size(&mut index, 20, 17);
        index.warm_totals();
        assert!(index.insert_record(20, "linked.bin", 10, false, false));
        assert_eq!(index.folder_tree_summary(ROOT), (34, 2, 1, 0));
        set_size(&mut index, 20, 21);
        assert_eq!(index.folder_tree_summary(ROOT), (42, 2, 1, 0));
        index.rebuild_children();
        assert_eq!(index.folder_tree_summary(ROOT), (42, 2, 1, 0));
        index.remove_record(20);
        assert!(!index.children.get(ROOT).unwrap_or_default().contains(&20));
        check(&index);
    }
}

#[test]
fn a_malformed_root_cannot_change_the_metrics_of_its_children() {
    let mut index = VolumeIndex::empty('C');
    assert!(index.insert_record(ROOT, "file.bin", ROOT, false, false));
    assert!(index.insert_record(10, "folder", ROOT, true, false));
    index.warm_totals();
    set_size(&mut index, ROOT, 10);
    assert_eq!(index.folder_tree_summary(ROOT), (0, 0, 1, 0));
    check(&index);
}

#[test]
fn a_reused_file_reference_cannot_resurrect_old_metrics_or_links() {
    let mut index = sample();
    assert!(index.insert_record(101, "linked.bin", 14, false, false));
    index.warm_totals();
    assert!(index.insert_record(101, "folder", 14, true, false));
    assert!(!index.hardlink_parents.contains_key(&101));
    assert!(!index.children.get(10).unwrap_or_default().contains(&101));
    assert!(index.move_record(101, "new.bin", 14, false, false));
    assert_eq!(index.records.get(&101).unwrap().allocated_size, 0);
    assert_eq!(index.folder_tree_summary(14), (32, 2, 0, 1));
    assert_eq!(index.folder_tree_summary(10), (12, 3, 2, 1));
    check(&index);
}

#[test]
fn a_directory_replaced_by_a_file_elsewhere_is_not_a_hardlink() {
    let mut index = sample();
    index.warm_totals();
    assert!(index.insert_record(11, "replacement.bin", 14, false, false));
    set_size(&mut index, 11, 50);
    assert_eq!(index.folder_tree_summary(10), (2, 1, 0, 0));
    assert_eq!(index.folder_tree_summary(14), (82, 2, 0, 0));
    check(&index);
    index.rebuild_children();
    index.warm_totals();
    check(&index);
}

#[test]
fn small_empty_and_unattached_directories_stay_current_without_reads() {
    let mut index = VolumeIndex::empty('C');
    index.warm_totals();
    assert!(index.insert_record(10, "empty", ROOT, true, false));
    assert!(index.insert_record(41, "nested", 40, true, true));
    assert!(index.insert_record(100, "data.bin", 41, false, false));
    set_size(&mut index, 100, 29);
    check(&index);
    assert!(index.insert_record(40, "parent", ROOT, true, false));
    check(&index);
    index.remove_record(40);
    set_size(&mut index, 100, 0);
    check(&index);
    assert!(index.insert_record(40, "parent", 10, true, false));
    check(&index);
    index.remove_record(100);
    index.remove_record(41);
    index.remove_record(40);
    index.remove_record(10);
    check(&index);
    assert!(index.subtree_totals.get().unwrap().values.is_empty());
}

#[test]
fn file_changes_reach_every_hardlink_and_only_visible_names_count() {
    let mut index = sample();
    index.warm_totals();
    let link = |parent_frn| FileLink {
        parent_frn,
        name: "shared.bin".into(),
    };
    assert!(index.set_file_links(104, &[link(12), link(11), link(14), link(14)]));
    let hidden = HashSet::from([11, 12]);
    let groups = index.exclusions_by_child(ROOT, &hidden);
    for size in [99, 1, 0, 17] {
        index.dir_modified_at.clear();
        set_size(&mut index, 104, size);
        check(&index);
        for parent in [ROOT, 10, 11, 12, 13, 14] {
            assert!(
                index.dir_modified_at.contains_key(&parent),
                "parent {parent}"
            );
        }
        assert_eq!(
            index.folder_tree_summary_excluding(ROOT, &hidden),
            walk(&index, ROOT, &hidden)
        );
        assert_eq!(index.child_summary(10, &groups), walk(&index, 10, &hidden));
    }
    assert!(index.move_record(104, "renamed.bin", 14, false, false));
    check(&index);
    assert!(index.set_file_links(104, &[link(0), link(ROOT), link(11)]));
    check(&index);
    assert!(index.move_record(104, "moved.bin", 13, false, false));
    check(&index);
    index.remove_record(104);
    check(&index);
}

#[test]
fn stale_edges_cannot_select_unrelated_files_for_zero_size_repair() {
    let mut index = sample();
    index.warm_totals();
    index.children.add_child(14, 104);
    index.children.add_child(14, 12);
    assert_eq!(index.folder_tree_summary(14), (32, 1, 0, 0));
    assert!(index.zero_size_candidates(14, None, 10).is_empty());
}

#[test]
fn a_directory_move_transfers_its_current_summary_including_hidden_descendants() {
    let mut index = sample();
    index.warm_totals();
    let hidden = HashSet::from([12]);
    for parent in [14, ROOT, 10] {
        assert!(index.move_record(11, "child", parent, true, false));
        check(&index);
        assert_eq!(
            index.folder_tree_summary_excluding(ROOT, &hidden),
            walk(&index, ROOT, &hidden)
        );
    }
    assert!(index.move_record(11, "file.bin", 10, false, false));
    set_size(&mut index, 11, 16);
    set_size(&mut index, 103, 26);
    check(&index);
    assert!(index.move_record(11, "child", 13, true, false));
    check(&index);
}

#[test]
fn a_cycle_can_be_created_edited_and_repaired_after_warming() {
    let mut index = sample();
    index.warm_totals();
    assert!(index.move_record(10, "folder", 12, true, false));
    assert_matches_walk(&index, "cycle created");
    set_size(&mut index, 103, 71);
    assert_matches_walk(&index, "cycle change");
    assert!(index.move_record(11, "restored", 14, true, false));
    assert_matches_walk(&index, "cycle broken");
    check(&index);
}

#[test]
fn an_overflowing_sum_can_shrink_and_subtract_hidden_contents_exactly() {
    let mut index = sample();
    set_size(&mut index, 103, u64::MAX);
    index.warm_totals();
    assert_eq!(index.folder_tree_summary(10).0, u64::MAX);
    assert_eq!(
        index
            .folder_tree_summary_excluding(10, &HashSet::from([12]))
            .0,
        6
    );
    set_size(&mut index, 103, 0);
    check(&index);
}

#[test]
fn sorted_inserts_and_out_of_order_replacements_keep_warm_totals() {
    let mut index = VolumeIndex::with_sorted_record_capacity('C', 4, 128);
    assert!(index.insert_record_untracked(10, "folder", ROOT, true, false));
    index.shrink_to_fit();
    index.warm_totals();
    for (frn, parent, size) in [(101, 10, 3), (102, 40, 4), (101, 40, 7), (101, 40, 0)] {
        let metrics = FileMetrics {
            logical_size: size,
            allocated_size: size,
        };
        assert!(
            index.insert_sorted_record_untracked(frn, "data.bin", parent, false, false, metrics)
        );
        check(&index);
    }
    assert!(index.insert_record_untracked(40, "attached", ROOT, true, false));
    check(&index);
}

#[test]
fn mixed_changes_match_a_full_walk_before_and_after_rebuilding() {
    let mut index = sample();
    index.warm_totals();
    let mut state = 12345u32;
    let mut choose = |count: u64| {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        u64::from(state >> 8) % count
    };
    for step in 0..500 {
        let file = 100 + choose(16);
        let parent = 10 + choose(5);
        match choose(7) {
            0 => index.remove_record(file),
            1 => assert!(index.move_record(file, "file.bin", parent, false, false)),
            2 => assert!(index.insert_record(file, "file.bin", parent, false, false)),
            3 => {
                let link = |parent_frn| FileLink {
                    parent_frn,
                    name: "linked.bin".into(),
                };
                index.set_file_links(file, &[link(parent), link(10 + choose(5))]);
            }
            4 => {
                let ancestor = [ROOT, 10, 13][choose(3) as usize];
                assert!(index.move_record(11, "nested", ancestor, true, false));
            }
            5 => {
                if index.records.get(&14).is_some() {
                    index.remove_record(14);
                } else {
                    assert!(index.insert_record(14, "folder", parent.min(13), true, false));
                }
            }
            _ => set_size(&mut index, file, choose(16)),
        }
        check(&index);
        if step % 50 == 0 {
            index.rebuild_children();
            index.warm_totals();
            check(&index);
        }
    }
}

#[test]
fn a_size_change_on_an_inconsistent_snapshot_never_wraps_the_totals() {
    let mut index = VolumeIndex::empty('C');
    assert!(index.insert_record(10, "folder", ROOT, true, false));
    assert!(index.insert_record(20, "file.bin", 10, false, false));
    set_size(&mut index, 20, 10);
    index.warm_totals();
    // A writer that bypasses the totals leaves the stored sum below the record.
    index.records.get_mut(&20).unwrap().size = 100;
    set_size(&mut index, 20, 5);
    let (size, files, _, zero) = index.folder_tree_summary(10);
    assert_eq!((size, files, zero), (5, 1, 0));
}
