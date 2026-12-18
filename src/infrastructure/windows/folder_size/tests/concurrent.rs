use super::*;
use std::sync::mpsc;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(5);

fn scan<'a>(
    pool: &'a ScanPool,
    cancel: &'a AtomicBool,
    progress: &'a (dyn Fn(u64) + Sync),
) -> Scan<'a> {
    Scan {
        pool,
        cancel,
        progress,
        progress_state: Default::default(),
        work: Default::default(),
    }
}

#[test]
fn a_busy_pool_does_not_block_an_independent_scan() {
    let pool = ScanPool::new(1);
    let slow = tempfile::tempdir().unwrap();
    let other = shallow_tree();
    let (started, waiting) = mpsc::channel();
    let (resume, gate) = mpsc::channel();
    let gate = Mutex::new(gate);
    let hold = |_| {
        started.send(()).unwrap();
        gate.lock().unwrap().recv_timeout(TIMEOUT).unwrap();
    };
    let cancel = AtomicBool::new(false);
    let blocked = scan(&pool, &cancel, &hold);
    pool.threads.in_place_scope(|scope| {
        blocked.submit(scope, path_to_wide(slow.path()));
        waiting.recv_timeout(TIMEOUT).unwrap();
        assert!(pool.try_reserve().is_none());
        let result = scan_with_pool(&pool, other.path(), &AtomicBool::new(false), &|_| {
            assert!(pool.threads.current_thread_index().is_none());
        })
        .unwrap();
        assert_eq!(result.total_size, 160);
        assert_eq!(result.file_count, 32);
        assert_eq!(result.folder_count, 32);
        resume.send(()).unwrap();
    });
    assert!(pool.try_reserve().is_some());
}

#[test]
fn progress_can_block_while_other_workers_merge_and_retain_the_final_total() {
    let pool = ScanPool::new(1);
    let (started, waiting) = mpsc::channel();
    let (resume, gate) = mpsc::channel();
    let gate = Mutex::new(gate);
    let seen = Mutex::new(Vec::new());
    let report = |size| {
        seen.lock().unwrap().push(size);
        if size == 0 {
            started.send(()).unwrap();
            gate.lock().unwrap().recv_timeout(TIMEOUT).unwrap();
        }
    };
    let cancel = AtomicBool::new(false);
    let scan = scan(&pool, &cancel, &report);
    std::thread::scope(|scope| {
        scope.spawn(|| scan.publish(FolderScanResult::default()));
        waiting.recv_timeout(TIMEOUT).unwrap();
        for _ in 0..3 {
            scan.publish(FolderScanResult {
                total_size: 5,
                file_count: 1,
                ..Default::default()
            });
        }
        resume.send(()).unwrap();
    });
    assert_eq!(scan.progress_state.lock().totals.file_count, 3);
    assert_eq!(seen.into_inner().unwrap(), [0, 5, 15]);
}

#[test]
fn a_cancelled_or_unwinding_worker_returns_its_slot() {
    let pool = ScanPool::new(1);
    let dir = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    for panic in [false, true] {
        cancel.store(false, Ordering::Relaxed);
        let stop = |_| {
            cancel.store(true, Ordering::Relaxed);
            assert!(!panic, "simulated callback panic");
        };
        let scan = scan(&pool, &cancel, &stop);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pool.threads.in_place_scope(|scope| {
                scan.submit(scope, path_to_wide(dir.path()));
            });
        }));
        assert_eq!(result.is_err(), panic);
        assert!(cancel.load(Ordering::Relaxed));
        let _slot = pool.try_reserve().expect("worker slot leaked");
        assert!(pool.try_reserve().is_none());
    }
}
