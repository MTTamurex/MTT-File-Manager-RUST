use std::collections::HashSet;
use std::sync::Mutex;

use super::*;

const ROOT: u64 = 5;

/// root
/// ├── open (10)
/// │   └── nested (12)
/// └── private (11)
///     └── inner (13)
///         └── deep (14)
fn sample() -> VolumeIndex {
    let mut index = VolumeIndex::empty('C');
    assert!(index.insert_record(ROOT, "", ROOT, true, false));
    assert!(index.insert_record(10, "open", ROOT, true, false));
    assert!(index.insert_record(11, "private", ROOT, true, false));
    assert!(index.insert_record(12, "nested", 10, true, false));
    assert!(index.insert_record(13, "inner", 11, true, false));
    assert!(index.insert_record(14, "deep", 13, true, false));
    assert!(index.insert_record(20, "file.txt", 11, false, false));
    index
}

fn always(work: &mut dyn FnMut()) -> bool {
    work();
    true
}

fn paths(index: &VolumeIndex, dirs: &[ScopeDir], root_path: &str) -> Vec<String> {
    (0..dirs.len())
        .map(|i| path_of(index, dirs, root_path, i))
        .collect()
}

#[test]
fn collects_directories_parents_first_with_paths() {
    let index = sample();
    let dirs = collect_dirs(&index, ROOT);
    let paths = paths(&index, &dirs, r"C:\");
    let paths: Vec<_> = paths.iter().map(String::as_str).collect();
    assert_eq!(paths.len(), 6);
    assert_eq!(paths[0], r"C:\");
    assert!(paths.contains(&r"C:\private\inner\deep"));
    assert!(dirs.windows(2).all(|pair| pair[0].depth <= pair[1].depth));
    for dir in &dirs[1..] {
        assert!(dir.parent.unwrap() < dirs.iter().position(|d| d.frn == dir.frn).unwrap());
    }
}

#[test]
fn denied_directory_hides_its_subtree_without_checking_it() {
    let index = sample();
    let dirs = collect_dirs(&index, ROOT);
    let paths = paths(&index, &dirs, r"C:\");
    let checked = Mutex::new(Vec::new());
    let restricted = build_restricted(
        &dirs,
        |i| {
            checked.lock().unwrap().push(paths[i].clone());
            paths[i] != r"C:\private"
        },
        always,
    );

    assert_eq!(restricted, HashSet::from([11]));
    let checked = checked.into_inner().unwrap();
    assert!(checked.contains(&r"C:\open\nested".to_string()));
    assert!(!checked.iter().any(|path| path.starts_with(r"C:\private\")));
}

#[test]
fn walk_rooted_below_a_denied_ancestor_checks_only_that_subtree() {
    let index = sample();
    let dirs = collect_dirs(&index, 13);
    assert_eq!(dirs.len(), 2);
    let paths = paths(&index, &dirs, r"C:\private\inner");
    assert_eq!(paths[1], r"C:\private\inner\deep");
    let restricted = build_restricted(&dirs, |i| !paths[i].ends_with("deep"), always);
    assert_eq!(restricted, HashSet::from([14]));
}

#[test]
fn failed_impersonation_fails_closed() {
    let dirs = collect_dirs(&sample(), ROOT);
    let restricted = build_restricted(&dirs, |_| true, |_| false);
    assert_eq!(restricted, HashSet::from([ROOT]));
}

#[test]
fn large_levels_are_checked_in_parallel_with_the_same_result() {
    let mut index = VolumeIndex::empty('C');
    assert!(index.insert_record(ROOT, "", ROOT, true, false));
    for frn in 100..1_100u64 {
        assert!(index.insert_record(frn, &format!("d{frn}"), ROOT, true, false));
    }
    let dirs = collect_dirs(&index, ROOT);
    let paths = paths(&index, &dirs, r"C:\");
    let restricted = build_restricted(&dirs, |i| !paths[i].ends_with('7'), always);
    let expected: HashSet<u64> = (100..1_100u64).filter(|frn| frn % 10 == 7).collect();
    assert_eq!(restricted, expected);
}
