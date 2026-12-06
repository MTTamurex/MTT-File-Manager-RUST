//! Opt-in Shell recycling timing: one sequential batch at a time against `run`.
use super::*;
use crate::infrastructure::copy_engine::CopyRuntime;
use crate::infrastructure::windows::recycle_bin;
use std::path::Path;
use std::time::{Duration, Instant};

const FILE_COUNT: usize = 1024;

fn create_files(root: &Path) -> Vec<PathBuf> {
    (0..FILE_COUNT)
        .map(|index| {
            let path = root.join(format!("synthetic-{index}.txt"));
            std::fs::write(&path, b"synthetic").unwrap();
            path
        })
        .collect()
}

/// Removes only the synthetic entries recycled from `root`.
fn purge_recycled_from(root: &Path) -> usize {
    let mut purged = 0;
    for item in recycle_bin::enumerate_recycle_bin().unwrap() {
        if !item.original_path.starts_with(root) {
            continue;
        }
        let data = &item.physical_path;
        let Some(suffix) = data
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix("$R"))
        else {
            continue;
        };
        let _ = std::fs::remove_dir_all(data);
        let _ = std::fs::remove_file(data);
        let _ = std::fs::remove_file(data.with_file_name(format!("$I{suffix}")));
        purged += 1;
    }
    purged
}

fn timed(label: &str, recycle: impl FnOnce(&[PathBuf], &Arc<CopyOperation>) -> bool) -> Duration {
    let temp = tempfile::tempdir().unwrap();
    let paths = create_files(temp.path());
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(paths.clone(), false);
    let started = Instant::now();
    assert!(recycle(&paths, &job.operation));
    let elapsed = started.elapsed();
    assert!(paths.iter().all(|path| !path.exists()));
    let purged = purge_recycled_from(temp.path());
    println!("[recycle-bench] files={FILE_COUNT} mode={label} elapsed={elapsed:?} purged={purged}");
    elapsed
}

#[test]
#[ignore = "recycles synthetic files through Shell; run with --ignored --nocapture"]
fn parallel_recycling_against_sequential_batches() {
    let _com = ComApartmentGuard::init_sta_best_effort();
    for _ in 0..2 {
        timed("sequential", |paths, operation| {
            paths.chunks(RECYCLE_BATCH_SIZE).all(|batch| {
                let outcome =
                    recycle::delete(batch, HWND::default(), operation.clone(), Arc::new(|_| {}))
                        .unwrap();
                outcome.failed.is_empty() && outcome.pending.is_empty() && !outcome.fatal
            })
        });
        for (label, direct) in [("parallel", false), ("direct", true)] {
            timed(label, |paths, operation| {
                run(
                    paths,
                    HWND::default(),
                    operation,
                    Arc::new(|_| {}),
                    &|_, _, _| false,
                    direct,
                )
            });
        }
    }
}

#[test]
#[ignore = "recycles a synthetic folder through Shell; run with --ignored --nocapture"]
fn folder_recycling_through_shell_against_direct() {
    let _com = ComApartmentGuard::init_sta_best_effort();
    for (label, direct) in [("shell", false), ("direct", true)] {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("synthetic-folder");
        std::fs::create_dir(&folder).unwrap();
        create_files(&folder);
        let runtime = CopyRuntime::default();
        let job = runtime.start_delete(vec![folder.clone()], false);
        let started = Instant::now();
        assert!(run(
            std::slice::from_ref(&folder),
            HWND::default(),
            &job.operation,
            Arc::new(|_| {}),
            &|_, _, _| false,
            direct,
        ));
        let elapsed = started.elapsed();
        assert!(!folder.exists());
        let purged = purge_recycled_from(temp.path());
        println!("[recycle-bench] folder files={FILE_COUNT} mode={label} elapsed={elapsed:?} purged={purged}");
    }
}
