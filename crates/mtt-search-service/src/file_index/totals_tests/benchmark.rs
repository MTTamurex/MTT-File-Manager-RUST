use super::{set_size, FileMetrics, VolumeIndex, ROOT};
use std::hint::black_box;
use std::time::Instant;

#[test]
#[ignore = "local index timing comparison, run alone in release mode"]
fn compare_folder_size_updates() {
    const DIRS: u64 = 1000;
    const FIRST: u64 = 10;
    for files in [1, 64] {
        let count = (DIRS * (files + 1)) as usize;
        let mut index = VolumeIndex::with_sorted_record_capacity('C', count, 16 * count);
        let dirs = FIRST..FIRST + DIRS;
        for dir in dirs.clone() {
            assert!(index.insert_sorted_record_untracked(
                dir,
                "folder",
                ROOT,
                true,
                false,
                FileMetrics::default(),
            ));
        }
        let first_file = |dir| FIRST + DIRS + (dir - FIRST) * files;
        for dir in dirs.clone() {
            for n in 0..files {
                assert!(index.insert_sorted_record_untracked(
                    first_file(dir) + n,
                    "file.bin",
                    dir,
                    false,
                    false,
                    FileMetrics {
                        logical_size: 10,
                        allocated_size: 16
                    },
                ));
            }
        }
        index.shrink_to_fit();
        let mut build = Vec::new();
        let mut reads = Vec::new();
        let mut updates = Vec::new();
        let mut refreshed = Vec::new();
        for round in 0..15 {
            index.clear_totals();
            let start = Instant::now();
            index.warm_totals();
            build.push(start.elapsed());
            let start = Instant::now();
            for dir in dirs.clone() {
                black_box(index.folder_tree_summary(dir));
            }
            reads.push(start.elapsed());
            let start = Instant::now();
            for dir in dirs.clone() {
                set_size(&mut index, first_file(dir), 11 + round);
            }
            updates.push(start.elapsed());
            let start = Instant::now();
            for dir in dirs.clone() {
                assert_eq!(index.folder_tree_summary(dir).0, files * 10 + 1 + round);
            }
            assert_eq!(
                index.folder_tree_summary(ROOT).0,
                DIRS * (files * 10 + 1 + round)
            );
            refreshed.push(start.elapsed());
        }
        for samples in [&mut build, &mut reads, &mut updates, &mut refreshed] {
            samples.sort_unstable();
        }
        let table = &index.subtree_totals.get().unwrap().values;
        let entry_bytes = std::mem::size_of::<(u64, super::super::Totals)>();
        println!(
            "Totals: {} nonempty parents, capacity {}, {} bytes per key/value before table overhead",
            table.len(), table.capacity(), entry_bytes,
        );
        println!(
            "Index median for {DIRS} folders x {files} files: build={:?} read={:?} update={:?} reread+root={:?}",
            build[7], reads[7], updates[7], refreshed[7],
        );
    }
}
