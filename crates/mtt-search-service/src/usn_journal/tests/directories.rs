//! Directory events that change client access scopes or folder totals.

use super::super::{USN_REASON_HARD_LINK_CHANGE, USN_REASON_SECURITY_CHANGE};
use super::{
    assert_marked, named_record, nested_tree, parse_usn_records, FILE_ATTRIBUTE_DIRECTORY,
    USN_REASON_BASIC_INFO_CHANGE, USN_REASON_CLOSE, USN_REASON_FILE_DELETE,
};

#[test]
fn a_directory_discovered_during_an_update_requires_an_access_check() {
    let mut index = nested_tree();
    let before = index.scope_seq();
    let data = named_record(30, 11, USN_REASON_CLOSE, FILE_ATTRIBUTE_DIRECTORY, "child");
    parse_usn_records(&data, &mut index, &mut 0, true).unwrap();
    assert_eq!(index.scope_changes_since(before), Some(vec![30]));
    assert!(index.pending_security_ids.contains(&30));
    let after = index.scope_seq();
    parse_usn_records(&data, &mut index, &mut 0, true).unwrap();
    assert_eq!(index.scope_seq(), after);
}

#[test]
fn changing_a_directory_acl_invalidates_visible_sizes_in_ancestor_tabs() {
    let mut index = nested_tree();
    let data = named_record(
        11,
        10,
        USN_REASON_SECURITY_CHANGE,
        FILE_ATTRIBUTE_DIRECTORY,
        "nested",
    );
    parse_usn_records(&data, &mut index, &mut 0, true).unwrap();
    assert_marked(&index, &[11, 10, 5]);
}

#[test]
fn unexpected_directory_move_rechecks_access_and_detaches_the_old_parent() {
    let mut index = nested_tree();
    assert!(index.insert_record(12, "other", 5, true, false));
    index.dir_security_ids.insert(11, 42);
    let before = index.scope_seq();
    let data = named_record(
        11,
        12,
        USN_REASON_BASIC_INFO_CHANGE,
        FILE_ATTRIBUTE_DIRECTORY,
        "nested",
    );
    parse_usn_records(&data, &mut index, &mut 0, true).unwrap();
    assert_eq!(index.scope_changes_since(before), Some(vec![11]));
    assert!(!index.dir_security_ids.contains_key(&11));
    assert!(index.pending_security_ids.contains(&11));
    assert_marked(&index, &[10, 12, 5]);
    assert_eq!(index.resolve_path_to_frn(r"C:\folder\nested"), None);
    assert_eq!(index.resolve_path_to_frn(r"C:\other\nested"), Some(11));
}

#[test]
fn hardlink_creation_and_deletion_refresh_all_affected_folder_sizes() {
    let mut index = nested_tree();
    assert!(index.insert_record(12, "other", 5, true, false));
    assert!(index.repair_zero_size(20, 23, std::time::Instant::now()));
    index.warm_totals();
    index.dir_modified_at.clear();
    let added = named_record(20, 12, USN_REASON_HARD_LINK_CHANGE, 0, "link.bin");
    parse_usn_records(&added, &mut index, &mut 0, true).unwrap();
    assert_eq!(index.folder_tree_summary(5).0, 46);
    assert_eq!(index.folder_tree_summary(12), (23, 1, 0, 0));
    assert_marked(&index, &[12, 5]);
    index.dir_modified_at.clear();
    let deleted = named_record(20, 12, USN_REASON_FILE_DELETE, 0, "link.bin");
    parse_usn_records(&deleted, &mut index, &mut 0, true).unwrap();
    assert_eq!(index.folder_tree_summary(5).0, 0);
    assert_eq!(index.folder_tree_summary(11), (0, 0, 0, 0));
    assert_eq!(index.folder_tree_summary(12), (0, 0, 0, 0));
    assert_marked(&index, &[11, 10, 12, 5]);
}
