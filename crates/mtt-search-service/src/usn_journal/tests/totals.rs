use super::{
    assert_marked, named_record, nested_tree, parse_usn_records, VolumeIndex,
    FILE_ATTRIBUTE_DIRECTORY, USN_REASON_CLOSE, USN_REASON_FILE_CREATE, USN_REASON_FILE_DELETE,
    USN_REASON_RENAME_NEW_NAME,
};

fn apply(index: &mut VolumeIndex, frn: u64, parent: u64, reason: u32, attrs: u32) {
    let data = named_record(frn, parent, reason, attrs, "entry");
    parse_usn_records(&data, index, &mut 0, true).unwrap();
}

#[test]
fn a_file_first_seen_on_rename_or_close_needs_a_size_read() {
    for reason in [USN_REASON_RENAME_NEW_NAME, USN_REASON_CLOSE] {
        let mut index = nested_tree();
        index.warm_totals();
        apply(&mut index, 21, 11, reason, 0);
        assert_eq!(index.folder_tree_summary(11), (0, 2, 0, 2));
        assert!(index.pending_size_refresh.contains(&21));
    }
}

#[test]
fn a_hardlink_change_survives_type_replacement_and_combined_rename_events() {
    for reason in [USN_REASON_FILE_CREATE, USN_REASON_RENAME_NEW_NAME] {
        let mut index = nested_tree();
        index.warm_totals();
        apply(
            &mut index,
            11,
            10,
            reason | super::super::USN_REASON_HARD_LINK_CHANGE,
            0,
        );
        assert!(index.pending_link_refresh.contains(&11));
        assert!(index.pending_size_refresh.contains(&11));
        assert_eq!(index.folder_tree_summary(10), (0, 1, 0, 1));
    }
}

#[test]
fn a_deleted_or_reused_id_must_not_keep_pending_file_reads() {
    for reason in [USN_REASON_FILE_DELETE, USN_REASON_FILE_CREATE] {
        let mut index = nested_tree();
        index.pending_size_refresh.insert(20);
        index.pending_link_refresh.insert(20);
        index.warm_totals();
        apply(&mut index, 20, 11, reason, FILE_ATTRIBUTE_DIRECTORY);
        assert!(!index.pending_size_refresh.contains(&20));
        assert!(!index.pending_link_refresh.contains(&20));
        assert_eq!(index.folder_tree_summary(11).1, 0);
    }
}

#[test]
fn replacing_a_linked_file_marks_every_old_parent_and_drops_old_permissions() {
    let mut index = nested_tree();
    assert!(index.insert_record(12, "other", 5, true, false));
    assert!(index.insert_record(20, "linked.bin", 12, false, false));
    index.warm_totals();
    apply(
        &mut index,
        20,
        12,
        USN_REASON_RENAME_NEW_NAME,
        FILE_ATTRIBUTE_DIRECTORY,
    );
    assert_marked(&index, &[11, 10, 12, 5]);
    assert!(index.pending_security_ids.contains(&20));
    assert_eq!(index.folder_tree_summary(11), (0, 0, 0, 0));
    index.dir_security_ids.insert(20, 17);
    index.dir_modified_at.clear();
    apply(&mut index, 20, 12, USN_REASON_RENAME_NEW_NAME, 0);
    assert!(!index.dir_security_ids.contains_key(&20));
    assert!(!index.pending_security_ids.contains(&20));
    assert!(index.pending_size_refresh.contains(&20));
    assert_marked(&index, &[12, 5]);
}

#[test]
fn root_normalization_for_notifications_matches_the_updated_totals() {
    let mut index = nested_tree();
    index.warm_totals();
    apply(&mut index, 21, 0, USN_REASON_FILE_CREATE, 0);
    assert_marked(&index, &[5]);
    index.dir_modified_at.clear();
    apply(&mut index, 21, 11, USN_REASON_RENAME_NEW_NAME, 0);
    assert_marked(&index, &[11, 10, 5]);
    index.dir_modified_at.clear();
    apply(&mut index, 21, 21, USN_REASON_RENAME_NEW_NAME, 0);
    assert_marked(&index, &[11, 10, 5]);
}
