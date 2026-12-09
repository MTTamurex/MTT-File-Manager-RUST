//! Permanent deletion throughput, by hand:
//! `cargo test --release --lib permanent::benchmark -- --ignored --nocapture`.
//! `MTT_DELETE_BENCH_DIR` picks the volume (a new temporary folder is made
//! inside it and removed), `MTT_DELETE_BENCH_FILES` the file count (default
//! 20000, in 40 folders), `MTT_DELETE_BENCH_THREADS` the thread counts to try
//! (default "1,2,4,8,16"). No paths are printed.
use super::*;
use crate::infrastructure::copy_engine::CopyRuntime;
use std::cell::Cell;
use std::time::Instant;

thread_local! {
    /// Threads instead of the drive's choice.
    pub(super) static THREADS: Cell<Option<usize>> = const { Cell::new(None) };
}

fn build(root: &Path, files: usize) -> PathBuf {
    let tree = root.join("tree");
    let folders = 40;
    for folder in 0..folders {
        let dir = tree.join(format!("folder-{folder}"));
        std::fs::create_dir_all(&dir).unwrap();
        for file in 0..files / folders {
            std::fs::write(dir.join(format!("file-{file}.bin")), [7u8; 512]).unwrap();
        }
    }
    tree
}

fn setting<T: std::str::FromStr>(name: &str) -> Option<T> {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
}

#[test]
#[ignore = "benchmark: creates and deletes many files"]
fn permanent_delete_throughput() {
    let files: usize = setting("MTT_DELETE_BENCH_FILES").unwrap_or(20_000);
    let threads: Vec<usize> = std::env::var("MTT_DELETE_BENCH_THREADS")
        .unwrap_or_else(|_| "1,2,4,8,16".into())
        .split(',')
        .filter_map(|value| value.trim().parse().ok())
        .collect();
    let base = std::env::var_os("MTT_DELETE_BENCH_DIR").map(PathBuf::from);
    let root = match &base {
        Some(base) => tempfile::tempdir_in(base).unwrap(),
        None => tempfile::tempdir().unwrap(),
    };
    for count in threads {
        THREADS.set(Some(count));
        for round in 0..2 {
            let tree = build(root.path(), files);
            let runtime = CopyRuntime::default();
            let job = runtime.start_delete(vec![tree.clone()], true);
            let started = Instant::now();
            delete(&tree, &job.operation).unwrap();
            println!(
                "{count} threads, round {round}: {files} files in {:.2} s",
                started.elapsed().as_secs_f64()
            );
            assert!(!tree.exists());
        }
    }
    THREADS.set(None);
}
