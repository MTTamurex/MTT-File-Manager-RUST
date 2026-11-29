use super::*;
use mtt_search_protocol::DiskAnalysisRecord;

fn rec(frn: u64, parent: u64, name: &str, size: u64, is_dir: bool) -> DiskAnalysisRecord {
    DiskAnalysisRecord {
        frn,
        parent_frn: parent,
        name: name.to_string(),
        size,
        allocated_size: size,
        is_dir,
        is_reparse: false,
    }
}

fn snapshot(records: Vec<DiskAnalysisRecord>) -> DiskAnalysisSnapshot {
    DiskAnalysisSnapshot {
        restricted: Default::default(),
        drive_letter: 'C',
        records,
    }
}

#[test]
fn builds_tree_with_orphan_and_cycle_safety() {
    let model = DiskAnalysisModel::build(snapshot(vec![
        rec(5, 5, "", 0, true),
        rec(10, 5, "dir", 0, true),
        rec(11, 10, "a.txt", 100, false),
        rec(12, 999, "orphan.bin", 50, false),
        // Cycle: unreachable component, must not hang nor aggregate.
        rec(20, 21, "cyc1", 0, true),
        rec(21, 20, "cyc2", 0, true),
    ]));

    assert_eq!(model.root, 1); // volume root record (frn 5)
                               // root children: dir + orphan (cycle members stay unreachable).
    let root_children = model.children(model.root);
    assert_eq!(root_children.len(), 2);

    assert_eq!(model.total_files, 2);
    assert_eq!(model.total_size, 150);
    assert_eq!(model.deepest_path, 2);
}

#[test]
fn reparse_dirs_are_not_descended() {
    let mut junction = rec(30, 5, "junction", 0, true);
    junction.is_reparse = true;
    let model = DiskAnalysisModel::build(snapshot(vec![
        rec(5, 5, "", 0, true),
        junction,
        rec(31, 30, "inside.txt", 5_000, false),
    ]));

    let junction_idx = model
        .nodes
        .iter()
        .position(|n| n.name == "junction")
        .unwrap() as u32;
    assert_eq!(model.nodes[junction_idx as usize].subtree_size, 0);
    assert_eq!(model.total_size, 0);
    assert_eq!(model.total_files, 0);
}

#[test]
fn aggregates_subtrees_and_categories() {
    let model = DiskAnalysisModel::build(snapshot(vec![
        rec(5, 5, "", 0, true),
        rec(10, 5, "docs", 0, true),
        rec(11, 10, "a.txt", 100, false),
        rec(12, 10, "b.pdf", 300, false),
        rec(13, 5, "vid.mp4", 600, false),
    ]));

    let docs_idx = model.nodes.iter().position(|n| n.name == "docs").unwrap() as u32;
    assert_eq!(model.nodes[docs_idx as usize].subtree_size, 400);
    assert_eq!(
        model.nodes[docs_idx as usize].category,
        FileCategory::Documents
    );
    assert_eq!(model.total_folders, 1);
    assert_eq!(model.total_files, 3);

    let docs = FileCategory::Documents.index();
    let video = FileCategory::Video.index();
    assert_eq!(model.category_totals.allocated[docs], 400);
    assert_eq!(model.category_totals.files[docs], 2);
    assert_eq!(model.category_totals.logical[docs], 400);
    assert_eq!(model.category_totals.allocated[video], 600);
    assert_eq!(model.category_totals.files[video], 1);
}

#[test]
fn keeps_logical_and_allocated_totals_independent() {
    let mut sparse = rec(11, 5, "sparse.bin", 1 << 40, false);
    sparse.allocated_size = 8_192;
    let model = DiskAnalysisModel::build(snapshot(vec![rec(5, 5, "", 0, true), sparse]));

    assert_eq!(model.total_size, 1 << 40);
    assert_eq!(model.total_allocated_size, 8_192);
    assert_eq!(
        model.category_totals.allocated[FileCategory::Other.index()],
        8_192
    );
    assert_eq!(
        model.category_totals.logical[FileCategory::Other.index()],
        1 << 40
    );
}

#[test]
fn subtree_file_counts_are_kept_per_node() {
    let model = DiskAnalysisModel::build(snapshot(vec![
        rec(5, 5, "", 0, true),
        rec(10, 5, "docs", 0, true),
        rec(11, 10, "a.txt", 100, false),
        rec(12, 10, "sub", 0, true),
        rec(13, 12, "b.txt", 50, false),
    ]));

    let docs_idx = model.nodes.iter().position(|n| n.name == "docs").unwrap() as u32;
    let sub_idx = model.nodes.iter().position(|n| n.name == "sub").unwrap() as u32;
    assert_eq!(model.nodes[docs_idx as usize].subtree_files, 2);
    assert_eq!(model.nodes[sub_idx as usize].subtree_files, 1);
    assert_eq!(model.nodes[model.root as usize].subtree_files, 2);
    // Files count themselves once.
    let a = model.nodes.iter().position(|n| n.name == "a.txt").unwrap();
    assert_eq!(model.nodes[a].subtree_files, 1);
}

#[test]
fn reparse_dirs_have_zero_file_count() {
    let mut junction = rec(30, 5, "junction", 0, true);
    junction.is_reparse = true;
    let model = DiskAnalysisModel::build(snapshot(vec![
        rec(5, 5, "", 0, true),
        junction,
        rec(31, 30, "inside.txt", 5_000, false),
    ]));
    assert_eq!(model.total_files, 0);
}

#[test]
fn csr_children_preserve_record_order() {
    let model = DiskAnalysisModel::build(snapshot(vec![
        rec(5, 5, "", 0, true),
        rec(10, 5, "b.txt", 2, false),
        rec(11, 5, "a.txt", 1, false),
        rec(12, 5, "sub", 0, true),
        rec(13, 5, "c.txt", 3, false),
    ]));

    let names: Vec<&str> = model
        .children(model.root)
        .iter()
        .map(|&idx| model.nodes[idx as usize].name.as_str())
        .collect();
    assert_eq!(names, vec!["b.txt", "a.txt", "sub", "c.txt"]);
}

#[test]
fn path_of_walks_parents() {
    let model = DiskAnalysisModel::build(snapshot(vec![
        rec(5, 5, "", 0, true),
        rec(10, 5, "dir", 0, true),
        rec(11, 10, "a.txt", 1, false),
    ]));
    let file_idx = model.nodes.iter().position(|n| n.name == "a.txt").unwrap() as u32;
    assert_eq!(model.path_of(file_idx), r"C:\dir\a.txt");
}

#[test]
fn restricted_directories_are_leaves_and_hidden_bytes_get_one_bucket() {
    let mut snapshot = snapshot(vec![
        rec(5, 5, "", 0, true),
        rec(10, 5, "open", 0, true),
        rec(11, 10, "a.txt", 7, false),
        rec(20, 5, "private", 0, true),
    ]);
    snapshot.restricted = mtt_search_protocol::RestrictedSpace {
        dir_frns: vec![20],
        size: 500,
        allocated_size: 512,
    };
    let model = DiskAnalysisModel::build(snapshot);

    let private = model
        .nodes
        .iter()
        .position(|n| n.name == "private")
        .unwrap() as u32;
    assert!(model.nodes[private as usize].is_restricted);
    assert!(model.nodes[private as usize].is_reparse);
    assert!(!model.is_synthetic(private));

    let bucket = model
        .restricted_bucket
        .expect("restricted bytes get a bucket");
    assert!(model.is_synthetic(bucket));
    assert!(model.nodes[bucket as usize].is_restricted);
    assert_eq!(model.nodes[bucket as usize].parent, model.root);
    assert_eq!(model.nodes[bucket as usize].subtree_size, 500);
    assert_eq!(model.total_size, 507);
    assert_eq!(model.total_allocated_size, 519);
    assert_eq!(model.total_files, 1);
}

#[test]
fn no_bucket_without_restricted_bytes() {
    let model = DiskAnalysisModel::build(snapshot(vec![rec(5, 5, "", 0, true)]));
    assert_eq!(model.restricted_bucket, None);
}
