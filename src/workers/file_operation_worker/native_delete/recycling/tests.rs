use super::*;
use crate::infrastructure::copy_engine::CopyRuntime;

#[test]
fn cancellation_before_recycling_never_submits_items_or_requests_fallback() {
    let paths = vec![PathBuf::from("source/file.txt")];
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(paths.clone(), false);
    job.operation.progress.cancel();

    let completed = run_with_recycler(
        &paths,
        &job.operation,
        Arc::new(|_| panic!("cancelled operation must not report removals")),
        &|_, _, _| panic!("cancelled operation must not request permanent deletion"),
        |_, _, _| panic!("cancelled operation must not submit items to Shell"),
    );

    assert!(!completed);
    let deletion = job.operation.deletion.as_ref().unwrap();
    assert_eq!(deletion.removed.load(Ordering::Relaxed), 0);
    assert_eq!(deletion.failures.load(Ordering::Relaxed), 0);
}

#[test]
fn unavailable_recycling_never_deletes_without_a_separate_permanent_answer() {
    for allow in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("file.txt");
        std::fs::write(&path, b"synthetic").unwrap();
        let runtime = CopyRuntime::default();
        let job = runtime.start_delete(vec![path.clone()], false);
        let completed = run_with_recycler(
            std::slice::from_ref(&path),
            &job.operation,
            Arc::new(|_| {}),
            &|_, kind, paths| {
                assert_eq!(kind, Kind::RecycleUnavailable);
                assert_eq!(paths, std::slice::from_ref(&path));
                assert!(path.exists());
                allow
            },
            |paths, _, _| {
                assert_eq!(paths, std::slice::from_ref(&path));
                Ok(recycle::BatchOutcome {
                    unavailable: vec![path.clone()],
                    ..Default::default()
                })
            },
        );
        assert_eq!(completed, allow);
        assert_eq!(path.exists(), !allow);
        assert_eq!(
            job.operation
                .deletion
                .as_ref()
                .unwrap()
                .used_permanent_fallback
                .load(Ordering::Relaxed),
            allow
        );
        temp.close().unwrap();
    }
}

#[test]
fn fallback_is_limited_to_the_unavailable_root_and_declining_preserves_pending_items() {
    let temp = tempfile::tempdir().unwrap();
    let paths: Vec<_> = (0..3)
        .map(|index| temp.path().join(format!("file-{index}.txt")))
        .collect();
    for path in &paths {
        std::fs::write(path, b"synthetic").unwrap();
    }
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(paths.clone(), false);
    let completed = run_with_recycler(
        &paths,
        &job.operation,
        Arc::new(|_| {}),
        &|_, kind, pending| {
            assert_eq!(kind, Kind::RecycleUnavailable);
            assert_eq!(pending, &paths[1..2]);
            false
        },
        |batch, _, _| {
            assert_eq!(batch, paths.as_slice());
            std::fs::remove_file(&paths[0]).unwrap();
            Ok(recycle::BatchOutcome {
                unavailable: vec![paths[1].clone()],
                pending: vec![paths[2].clone()],
                ..Default::default()
            })
        },
    );
    assert!(!completed);
    assert!(!paths[0].exists());
    assert!(paths[1].exists());
    assert!(paths[2].exists());
    temp.close().unwrap();
}

#[test]
fn accepted_fallback_processes_pending_batch_and_cancellation_stops_remaining_items() {
    use crate::infrastructure::delete_engine::confirmation::{ask, tests::wait_for_request};

    for cancel_after_first_recycle in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let paths: Vec<_> = (0..3)
            .map(|index| temp.path().join(format!("file-{index}.txt")))
            .collect();
        for path in &paths {
            std::fs::write(path, b"synthetic").unwrap();
        }
        let recycled = temp.path().join("recycled");
        std::fs::create_dir(&recycled).unwrap();
        let runtime = CopyRuntime::default();
        let job = runtime.start_delete(paths.clone(), false);
        let operation = job.operation.clone();
        let control = operation.clone();
        let cancellation_trigger = paths[1].clone();
        let observer: RemovalObserver = Arc::new(move |removed_path| {
            if cancel_after_first_recycle && removed_path == cancellation_trigger {
                control.progress.cancel();
            }
        });
        let (sender, receiver) = std::sync::mpsc::channel();
        let worker_paths = paths.clone();
        let worker_recycled = recycled.clone();
        let worker = std::thread::spawn(move || {
            let first_call = std::sync::atomic::AtomicBool::new(true);
            let completed = run_with_recycler(
                &worker_paths,
                &operation,
                observer.clone(),
                &ask,
                |batch, operation, observer| {
                    if first_call.swap(false, Ordering::Relaxed) {
                        return Ok(recycle::BatchOutcome {
                            unavailable: vec![worker_paths[0].clone()],
                            pending: worker_paths[1..].to_vec(),
                            ..Default::default()
                        });
                    }
                    assert!(
                        !operation
                            .deletion
                            .as_ref()
                            .unwrap()
                            .permanent_phase
                            .load(Ordering::Relaxed),
                        "recycling must not inherit the permanent-fallback UI phase"
                    );

                    let mut pending = Vec::new();
                    for (index, path) in batch.iter().enumerate() {
                        if operation.progress.is_cancelled() {
                            pending.extend(batch[index..].iter().cloned());
                            break;
                        }
                        std::fs::rename(path, worker_recycled.join(path.file_name().unwrap()))
                            .unwrap();
                        operation.deletion.as_ref().unwrap().recycled();
                        observer(path);
                        if operation.progress.is_cancelled() {
                            pending.extend(batch[index + 1..].iter().cloned());
                            break;
                        }
                    }
                    Ok(recycle::BatchOutcome {
                        pending,
                        cancelled: operation.progress.is_cancelled(),
                        ..Default::default()
                    })
                },
            );
            let _ = sender.send(completed);
        });

        let request = wait_for_request(&job.operation);
        assert_eq!(request.paths, paths[..1]);
        assert!(job
            .operation
            .deletion
            .as_ref()
            .unwrap()
            .confirmation
            .respond_with_scope(request.id, true, true));
        let completed = receiver.recv_timeout(std::time::Duration::from_secs(5));
        if completed.is_err() {
            job.operation.progress.cancel();
        }
        worker.join().unwrap();

        assert_eq!(completed, Ok(!cancel_after_first_recycle));
        assert!(!paths[0].exists(), "the confirmed fallback root is removed");
        assert!(
            !paths[1].exists(),
            "the first pending item was recycled (cancel={cancel_after_first_recycle})"
        );
        assert_eq!(
            paths[2].exists(),
            cancel_after_first_recycle,
            "cancellation preserves items not yet processed"
        );
        assert!(
            recycled.join(paths[1].file_name().unwrap()).exists(),
            "the successfully recycled item is retained in the test bin"
        );
        assert_eq!(
            recycled.join(paths[2].file_name().unwrap()).exists(),
            !cancel_after_first_recycle
        );
        temp.close().unwrap();
    }
}

fn submitted_batch_sizes(count: usize) -> Vec<usize> {
    let paths: Vec<_> = (0..count)
        .map(|index| PathBuf::from(format!("synthetic/file-{index}.txt")))
        .collect();
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(paths.clone(), false);
    let batch_sizes = std::sync::Mutex::new(Vec::new());
    let completed = run_with_recycler(
        &paths,
        &job.operation,
        Arc::new(|_| {}),
        &|_, _, _| true,
        |batch, _, _| {
            batch_sizes.lock().unwrap().push(batch.len());
            Ok(recycle::BatchOutcome::default())
        },
    );
    assert!(completed);
    let mut sizes = batch_sizes.into_inner().unwrap();
    sizes.sort_unstable();
    sizes
}

#[test]
fn small_selections_keep_one_bounded_shell_batch_per_round() {
    assert_eq!(submitted_batch_sizes(1), [1]);
    assert_eq!(
        submitted_batch_sizes(PARALLEL_MIN_ITEMS - 1),
        [
            PARALLEL_MIN_ITEMS - 1 - RECYCLE_BATCH_SIZE,
            RECYCLE_BATCH_SIZE
        ]
    );
}

#[test]
fn large_selections_are_split_across_bounded_parallel_batches() {
    let full_round = RECYCLE_WORKERS * RECYCLE_BATCH_SIZE;
    let sizes = submitted_batch_sizes(full_round + PARALLEL_MIN_ITEMS);
    assert!(sizes.iter().all(|size| *size <= RECYCLE_BATCH_SIZE));
    assert_eq!(sizes.len(), 2 * RECYCLE_WORKERS);
    assert_eq!(sizes.iter().sum::<usize>(), full_round + PARALLEL_MIN_ITEMS);
}

#[test]
fn parallel_outcomes_ask_for_each_unavailable_root_in_order_and_retry_pending_items() {
    let paths: Vec<_> = (0..PARALLEL_MIN_ITEMS)
        .map(|index| PathBuf::from(format!("synthetic/file-{index}.txt")))
        .collect();
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(paths.clone(), false);
    let asked = std::sync::Mutex::new(Vec::new());
    let retried = std::sync::Mutex::new(Vec::new());
    let completed = run_with_recycler(
        &paths,
        &job.operation,
        Arc::new(|_| {}),
        &|_, kind, pending| {
            assert_eq!(kind, Kind::RecycleUnavailable);
            asked.lock().unwrap().extend_from_slice(pending);
            false
        },
        |batch, _, _| {
            if batch.len() == 1 {
                retried.lock().unwrap().push(batch[0].clone());
                return Ok(recycle::BatchOutcome::default());
            }
            Ok(recycle::BatchOutcome {
                unavailable: vec![batch[0].clone()],
                pending: batch[1..2].to_vec(),
                ..Default::default()
            })
        },
    );
    assert!(!completed);
    // The first refusal cancels; no further consent or retry is requested.
    assert_eq!(*asked.lock().unwrap(), [paths[0].clone()]);
    assert!(retried.lock().unwrap().is_empty());
    assert!(job.operation.progress.is_cancelled());
}

#[test]
fn accepted_parallel_fallbacks_run_one_at_a_time_then_pending_items_are_retried() {
    let temp = tempfile::tempdir().unwrap();
    let paths: Vec<_> = (0..PARALLEL_MIN_ITEMS)
        .map(|index| {
            let path = temp.path().join(format!("file-{index}.txt"));
            std::fs::write(&path, b"synthetic").unwrap();
            path
        })
        .collect();
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(paths.clone(), false);
    let asked = std::sync::Mutex::new(Vec::new());
    let completed = run_with_recycler(
        &paths,
        &job.operation,
        Arc::new(|_| {}),
        &|_, _, pending| {
            asked.lock().unwrap().extend_from_slice(pending);
            true
        },
        |batch, _, _| {
            if batch.len() < RECYCLE_WORKERS * 2 {
                for path in batch {
                    std::fs::remove_file(path).unwrap();
                }
                return Ok(recycle::BatchOutcome::default());
            }
            for path in &batch[2..] {
                std::fs::remove_file(path).unwrap();
            }
            Ok(recycle::BatchOutcome {
                unavailable: vec![batch[0].clone()],
                pending: vec![batch[1].clone()],
                ..Default::default()
            })
        },
    );
    assert!(completed);
    let per_batch = PARALLEL_MIN_ITEMS / RECYCLE_WORKERS;
    let expected: Vec<_> = (0..RECYCLE_WORKERS)
        .map(|worker| paths[worker * per_batch].clone())
        .collect();
    assert_eq!(*asked.lock().unwrap(), expected);
    assert!(paths.iter().all(|path| !path.exists()));
    let deletion = job.operation.deletion.as_ref().unwrap();
    assert_eq!(deletion.failures.load(Ordering::Relaxed), 0);
    temp.close().unwrap();
}
