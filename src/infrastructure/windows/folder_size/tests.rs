use super::*;
use std::sync::Mutex;

mod concurrent;

#[test]
fn shallow_subfolders_publish_progress_before_the_final_total() {
    let root = tempfile::tempdir().unwrap();
    for name in ["folder-a", "folder-b", "folder-c"] {
        let child = root.path().join(name);
        std::fs::create_dir(&child).unwrap();
        std::fs::write(child.join("file.txt"), [0u8; 10]).unwrap();
    }
    let progress = Mutex::new(Vec::new());
    let result =
        calculate_folder_size_parallel(root.path(), &Arc::new(AtomicBool::new(false)), |size| {
            progress.lock().unwrap().push(size)
        })
        .unwrap();

    assert_eq!(result.total_size, 30);
    assert_eq!(result.file_count, 3);
    assert_eq!(result.folder_count, 3);
    let progress = progress.into_inner().unwrap();
    assert!(progress.iter().any(|&size| size > 0 && size < 30));
    assert_eq!(progress.last(), Some(&30));
}

fn shallow_tree() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for i in 0..32 {
        let dir = root.path().join(format!("dir-{i}"));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("file.txt"), [0; 5]).unwrap();
    }
    root
}

#[test]
fn immediate_subfolders_run_on_the_dedicated_pool_even_without_grandchildren() {
    let root = shallow_tree();
    let pool = ScanPool::new(2);
    let from_pool = AtomicBool::new(false);
    let progress = Mutex::new(Vec::new());
    let result = scan_with_pool(&pool, root.path(), &AtomicBool::new(false), &|size| {
        if size > 0 && pool.threads.current_thread_index().is_some() {
            from_pool.store(true, Ordering::Relaxed);
        }
        progress.lock().unwrap().push(size);
    })
    .unwrap();
    assert!(from_pool.load(Ordering::Relaxed));
    assert_eq!(result.total_size, 160);
    assert_eq!(result.file_count, 32);
    assert_eq!(result.folder_count, 32);
    let progress = progress.into_inner().unwrap();
    assert!(progress.is_sorted());
    assert_eq!(progress.last(), Some(&160));
}

#[test]
fn child_paths_are_available_before_the_parent_finishes_listing() {
    let root = tempfile::tempdir().unwrap();
    for i in 0..300 {
        std::fs::create_dir(root.path().join(format!("dir-{i}"))).unwrap();
    }
    let cancel = AtomicBool::new(false);
    let children = std::cell::Cell::new(0);
    let tail = scan_dir_wide_local(
        &path_to_wide(root.path()),
        &cancel,
        |_| children.set(children.get() + 1),
        |batch| {
            assert_eq!(children.get(), batch.folder_count);
            assert!((1..300).contains(&batch.folder_count));
            cancel.store(true, Ordering::Relaxed);
        },
    );
    assert!(cancel.load(Ordering::Relaxed));
    assert_eq!(tail, FolderScanResult::default());
}

#[test]
fn cancelling_from_a_child_stops_progress_and_discards_partial_totals() {
    let root = shallow_tree();
    let cancel = Arc::new(AtomicBool::new(false));
    let result = calculate_folder_size_parallel(root.path(), &cancel, |size| {
        assert!(!cancel.load(Ordering::Relaxed));
        if size > 0 {
            assert_eq!(size, 5);
            cancel.store(true, Ordering::Relaxed);
        }
    });
    assert!(cancel.load(Ordering::Relaxed));
    assert!(result.is_none());
}

#[test]
fn parallel_leaf_scans_publish_their_accumulated_sizes() {
    let root = tempfile::tempdir().unwrap();
    let parent = root.path().join("folder");
    std::fs::create_dir(&parent).unwrap();
    for name in ["folder-a", "folder-b", "folder-c"] {
        let child = parent.join(name);
        std::fs::create_dir(&child).unwrap();
        std::fs::write(child.join("file.txt"), [0u8; 10]).unwrap();
    }
    let progress = Mutex::new(Vec::new());
    let result =
        calculate_folder_size_parallel(root.path(), &Arc::new(AtomicBool::new(false)), |size| {
            progress.lock().unwrap().push(size)
        })
        .unwrap();

    assert_eq!(result.total_size, 30);
    assert_eq!(result.file_count, 3);
    assert_eq!(result.folder_count, 4);
    let progress = progress.into_inner().unwrap();
    assert!(progress.iter().any(|&size| size > 0));
    assert_eq!(progress.iter().max(), Some(&result.total_size));
}

#[test]
fn large_flat_directory_reports_progress_before_enumeration_finishes() {
    let root = tempfile::tempdir().unwrap();
    for index in 0..600 {
        std::fs::write(root.path().join(format!("file-{index}.txt")), [0u8; 1]).unwrap();
    }
    let progress = Mutex::new(Vec::new());
    let result =
        calculate_folder_size_parallel(root.path(), &Arc::new(AtomicBool::new(false)), |size| {
            progress.lock().unwrap().push(size)
        })
        .unwrap();

    assert_eq!(result.total_size, 600);
    assert_eq!(result.file_count, 600);
    assert!(progress
        .into_inner()
        .unwrap()
        .iter()
        .any(|&size| size > 0 && size < 600));
}

#[test]
fn large_directory_scan_observes_cancellation_during_enumeration() {
    let root = tempfile::tempdir().unwrap();
    for index in 0..600 {
        std::fs::write(root.path().join(format!("file-{index}.txt")), [0u8; 1]).unwrap();
    }
    let cancel = AtomicBool::new(false);
    let mut result = FolderScanResult::default();
    let tail = scan_dir_wide_local(
        &path_to_wide(root.path()),
        &cancel,
        |_| unreachable!(),
        |batch| {
            result.merge(batch);
            cancel.store(true, Ordering::Relaxed);
        },
    );
    result.merge(tail);

    assert!(cancel.load(Ordering::Relaxed));
    assert!(result.file_count > 0 && result.file_count < 600);
}

#[test]
fn recursive_progress_includes_pending_ancestors_without_double_counting() {
    let root = tempfile::tempdir().unwrap();
    let mut current = root.path().to_path_buf();
    for _ in 0..4 {
        std::fs::write(current.join("file.txt"), [0u8; 10]).unwrap();
        current = current.join("folder");
        std::fs::create_dir(&current).unwrap();
    }
    for index in 0..600 {
        std::fs::write(current.join(format!("file-{index}.txt")), [0u8; 1]).unwrap();
    }
    let progress = Mutex::new(Vec::new());
    let result =
        calculate_folder_size_parallel(root.path(), &Arc::new(AtomicBool::new(false)), |size| {
            progress.lock().unwrap().push(size)
        })
        .unwrap();

    assert_eq!(result.total_size, 640);
    assert_eq!(result.file_count, 604);
    assert_eq!(result.folder_count, 4);
    let progress = progress.into_inner().unwrap();
    assert!(progress.iter().any(|&size| size > 40 && size < 640));
    assert!(progress.iter().all(|&size| size <= 640));
    assert_eq!(progress.last(), Some(&640));
}

#[test]
fn overlapping_batches_and_nested_branches_count_each_entry_once() {
    let root = tempfile::tempdir().unwrap();
    for i in 0..2 {
        let dir = root.path().join(format!("dir-{i}"));
        std::fs::create_dir(&dir).unwrap();
        for j in 0..3 {
            let nested = dir.join(format!("nested-{j}"));
            std::fs::create_dir(&nested).unwrap();
            if j > 0 {
                std::fs::write(nested.join("file.txt"), [0; 3]).unwrap();
            }
        }
        for j in 0..260 {
            std::fs::write(dir.join(format!("file-{j}.txt")), [0; 2]).unwrap();
        }
    }
    std::fs::write(root.path().join("file.txt"), [0; 7]).unwrap();
    let expected = FolderScanResult {
        total_size: 7 + 2 * (260 * 2 + 2 * 3),
        file_count: 1 + 2 * (260 + 2),
        folder_count: 2 * (1 + 3),
        ..Default::default()
    };

    let progress = Mutex::new(Vec::new());
    let actual =
        calculate_folder_size_parallel(root.path(), &Arc::new(AtomicBool::new(false)), |size| {
            progress.lock().unwrap().push(size);
        });
    assert_eq!(actual, Some(expected));
    let progress = progress.into_inner().unwrap();
    assert!(progress.is_sorted());
    assert_eq!(progress.last(), Some(&expected.total_size));
}

#[test]
fn an_unreadable_root_preserves_the_windows_error() {
    let root = tempfile::tempdir().unwrap();
    let result = calculate_folder_size_parallel(
        &root.path().join("missing"),
        &Arc::new(AtomicBool::new(false)),
        |_| {},
    )
    .unwrap();
    assert_eq!(result.inaccessible_dir_count, 1);
    assert_ne!(result.last_error_code, 0);
    assert_eq!(result.total_size, 0);
}
