//! Time just the scan, with a flat shader cache and a nested download cache.
//! Run with `cargo test --lib cleanup_scan::tests::benchmark -- --ignored --nocapture`.
//! Set `MTT_CLEANUP_BENCH_THREADS` to compare serial and parallel checks on a local SSD.
//! The test executable has no access to the installed service's index.

use super::*;
use std::time::Instant;

fn enumerate(root: &Path) -> usize {
    let mut count = 0;
    for entry in std::fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        count += 1;
        if entry.metadata().unwrap().is_dir() {
            count += enumerate(&entry.path());
        }
    }
    count
}

#[test]
#[ignore = "manual throughput measurement using synthetic cache files"]
fn scan_cache_trees() {
    let fixture = tempfile::tempdir().unwrap();
    let flat = fixture.path().join("flat");
    let nested = fixture.path().join("nested");
    std::fs::create_dir(&flat).unwrap();
    for shard in 0..64 {
        let dir = nested.join("content").join(format!("{shard:02}"));
        std::fs::create_dir_all(&dir).unwrap();
        for index in 0..64 {
            std::fs::write(dir.join(format!("file-{index}")), b"data").unwrap();
            std::fs::write(flat.join(format!("file-{shard}-{index}")), b"data").unwrap();
        }
    }
    for (name, root, count) in [("flat", flat, 4096), ("nested", nested, 1)] {
        let started = Instant::now();
        let entries = enumerate(&root);
        println!(
            "{name}: local listing of {entries} entries: {:.1?}",
            started.elapsed()
        );
        let job = make_job(None, cancel_flag(), vec![category_for(root)]);
        let mut times = [Duration::ZERO; 5];
        for elapsed in &mut times {
            *job.progress.lock().unwrap() = CleanupScanProgress::default();
            let start = Instant::now();
            let result = scan_all(&job).unwrap();
            *elapsed = start.elapsed();
            assert!(!result.truncated);
            assert_eq!(result.candidates.len(), count);
            assert_eq!(result.candidates.iter().map(|c| c.size).sum::<u64>(), 16384);
            assert_eq!(job.progress.lock().unwrap().examined, entries as u64);
        }
        times.sort_unstable();
        println!("{name}: 4096 files, median {:.1?} ({times:.1?})", times[2]);
        if std::env::var_os("MTT_CLEANUP_BENCH_THREADS").is_some() {
            compare_workers(&job);
        }
    }
}

fn compare_workers(job: &CleanupScanJob) {
    let mut pins = FolderPins::new();
    let (categories, _) = verified_categories(job, &mut pins);
    let root = &categories[0].roots[0];
    if !crate::infrastructure::delete_engine::permanent::on_local_solid_state(root) {
        return;
    }
    for workers in [1, 4, 8, 12, 16] {
        let pool = (workers > 1).then(|| walk::ScanPool::new(workers).unwrap());
        let scan = Scan {
            job,
            pool: pool.as_ref(),
        };
        let mut times = [Duration::ZERO; 3];
        for elapsed in &mut times {
            *job.progress.lock().unwrap() = CleanupScanProgress::default();
            let mut items = Vec::new();
            let started = Instant::now();
            assert!(!scan_root(
                scan,
                &categories[0],
                root,
                &pins,
                MAX_CANDIDATES_PER_CATEGORY,
                &mut items
            ));
            *elapsed = started.elapsed();
            assert_eq!(items.iter().map(|c| c.size).sum::<u64>(), 16384);
        }
        times.sort_unstable();
        println!("{workers} workers: median {:.1?} ({times:.1?})", times[1]);
    }
}
