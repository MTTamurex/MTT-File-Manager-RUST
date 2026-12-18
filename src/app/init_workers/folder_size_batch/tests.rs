use super::*;
use crate::app::folder_size_state::BatchJob;

fn row(epoch: u64) -> BatchSizeRequest {
    (
        format!(r"X:\Data\child{epoch}").into(),
        1,
        epoch,
        BatchJob::default(),
    )
}

fn exercise(
    requests: impl IntoIterator<Item = BatchSizeRequest>,
    run: impl FnOnce(&mut Queue<'_>, mpsc::Receiver<BatchSizeResult>),
) {
    let (send, input) = mpsc::channel();
    let (output, results) = mpsc::channel();
    for request in requests {
        send.send(request).unwrap();
    }
    drop(send);
    let generation = AtomicU64::new(1);
    let activity = Arc::new(DeleteActivity::default());
    let ctx = egui::Context::default();
    let client = FolderSizeClient::default();
    let mut queue = Queue::new(input, &output, &generation, &activity, &ctx, &client);
    run(&mut queue, results);
}

#[test]
fn groups_are_bounded_and_leave_unrelated_jobs_for_the_panel() {
    let mut stale = row(0);
    stale.1 = 0;
    let panel = row(1);
    assert!(panel.3.try_claim());
    let mut other = row(36);
    other.0 = r"X:\Other\folder".into();
    let input = [stale, panel]
        .into_iter()
        .chain((2..36).map(row))
        .chain([other.clone()]);
    exercise(input, |queue, _| {
        let (first, _) = queue.group(|_| true).unwrap();
        assert_eq!(first.len(), MAX_FOLDER_SIZE_BATCH);
        assert_eq!(first[0].2, 2);
        let (second, _) = queue.group(|_| true).unwrap();
        assert_eq!(second.len(), 2);
        assert_eq!(second[1].2, 35);
        assert!(other.3.try_claim());
        assert!(queue.group(|_| true).is_none());
    });
}

#[test]
fn local_scans_are_claimed_one_at_a_time() {
    let other = row(2);
    exercise([row(1), other.clone()], |queue, _| {
        let (group, indexed) = queue.group(|_| false).unwrap();
        assert_eq!(group.len(), 1);
        assert!(!indexed);
        assert!(other.3.try_claim());
        assert!(queue.group(|_| false).is_none());
    });
}

#[test]
fn completed_slots_keep_their_epoch_and_only_missing_slots_retry() {
    exercise((1..=3).map(row), |queue, results| {
        let (group, _) = queue.group(|_| true).unwrap();
        queue.resolve(group, |parent, names, _| {
            assert_eq!(parent, r"X:\Data");
            assert_eq!(names, ["child1", "child2", "child3"]);
            Ok(vec![
                Some(FolderMeasurement {
                    bytes: 0,
                    files: 0,
                    folders: 0,
                }),
                None,
                Some(FolderMeasurement {
                    bytes: 12,
                    files: 4,
                    folders: 3,
                }),
            ])
        });
        let first = results.try_recv().unwrap();
        assert_eq!(first.summary, Some(FolderContentSummary::complete(0, 0, 0)));
        assert_eq!(first.request_epoch, 1);
        let last = results.try_recv().unwrap();
        assert_eq!(last.request_epoch, 3);
        assert_eq!(last.summary, Some(FolderContentSummary::complete(12, 4, 3)));
        assert!(last.complete && !last.cancelled && !last.service_failure);
        assert!(results.try_recv().is_err());
        let (unresolved, indexed) = queue.next().unwrap();
        assert!(indexed);
        assert_eq!(unresolved.2, 2);
        assert!(!unresolved.3.try_claim());
        assert!(queue.next().is_none());
    });
}

#[test]
fn wrong_reply_length_retries_every_row_without_publishing_partial_totals() {
    for count in [1, 3] {
        exercise([row(1), row(2)], |queue, results| {
            let (group, _) = queue.group(|_| true).unwrap();
            let slot = Some(FolderMeasurement {
                bytes: 3,
                files: 1,
                folders: 0,
            });
            queue.resolve(group, |_, _, _| Ok(vec![slot; count]));
            assert!(results.try_recv().is_err());
            let epochs: Vec<_> = queue.map(|(request, _)| request.2).collect();
            assert_eq!(epochs, [1, 2]);
        });
    }
}

#[test]
fn panel_can_take_an_unresolved_row_before_its_individual_retry() {
    let last = row(2);
    exercise([row(1), last.clone()], |queue, results| {
        let (group, _) = queue.group(|_| true).unwrap();
        queue.resolve(group, |_, _, _| Ok(vec![None, None]));
        let (first, _) = queue.next().unwrap();
        assert_eq!(first.2, 1);
        assert!(last.3.try_claim());
        assert!(queue.next().is_none());
        assert!(results.try_recv().is_err());
    });
}

#[test]
fn retry_omits_cancelled_rows_without_shifting_the_other_totals() {
    use std::cell::Cell;

    exercise((1..=3).map(row), |queue, results| {
        let (group, _) = queue.group(|_| true).unwrap();
        let cancel = group[1].3.cancel.clone();
        let retried = Cell::new(false);
        queue.resolve(group, |_, names, _| {
            if !retried.replace(true) {
                assert_eq!(names, ["child1", "child2", "child3"]);
                cancel.store(true, Ordering::Release);
                return Err("Index refresh pending".into());
            }
            assert_eq!(names, ["child1", "child3"]);
            Ok([1, 3]
                .map(|bytes| {
                    Some(FolderMeasurement {
                        bytes,
                        files: 1,
                        folders: 0,
                    })
                })
                .to_vec())
        });
        let rows: Vec<_> = results.try_iter().collect();
        assert_eq!(rows.len(), 3);
        for row in rows {
            if row.request_epoch == 2 {
                assert!(row.cancelled && row.summary.is_none());
            } else {
                assert_eq!(row.summary.unwrap().total_size, row.request_epoch);
            }
        }
        assert!(queue.next().is_none());
    });
}

#[test]
fn legacy_service_gets_individual_queries_in_order() {
    exercise((0..35).map(row), |queue, results| {
        let (group, _) = queue.group(|_| true).unwrap();
        queue.resolve(group, |_, _, _| Err("Invalid request".into()));
        assert!(queue.legacy_until.is_some());
        for i in 0..MAX_FOLDER_SIZE_BATCH {
            let (request, indexed) = queue.next().unwrap();
            assert_eq!(request.2, i as u64);
            assert!(indexed);
        }
        for i in MAX_FOLDER_SIZE_BATCH..35 {
            let (group, indexed) = queue.group(|_| true).unwrap();
            assert!(indexed);
            assert_eq!(group.len(), 1);
            assert_eq!(group[0].2, i as u64);
        }
        assert!(results.try_recv().is_err());
    });
}

#[test]
fn service_failure_parks_the_volume_once_for_all_siblings() {
    let requests = (0..4).map(|i| {
        let mut request = row(i);
        request.0 = format!(r"Y:\Data\child{i}").into();
        request
    });
    exercise(requests, |queue, results| {
        let (mut first, _) = queue.group(|_| true).unwrap();
        let second = first.split_off(2);
        queue.resolve(first, |_, _, _| Err("Sizes unavailable".into()));
        queue.resolve(second, |_, _, _| panic!("volume is paused"));
        let rows: Vec<_> = results.try_iter().collect();
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|row| row.complete
            && row.service_failure
            && !row.cancelled
            && row.summary.is_none()));
        assert!(queue.next().is_none());
        folder_size_service::volume_pauses().record(&rows[0].folder_path, &Ok(()), Instant::now());
    });
}

#[test]
fn deletion_before_and_during_ipc_only_cancels_affected_rows() {
    exercise((1..=3).map(row), |queue, results| {
        let activity = queue.deletions.clone();
        let _already_deleting = activity.begin(&[row(1).0]);
        let (group, _) = queue.group(|_| true).unwrap();
        queue.resolve(group, |_, names, cancelled| {
            assert_eq!(names, ["child2", "child3"]);
            let _started = activity.begin(&[row(2).0]);
            assert!(!cancelled());
            Ok(vec![
                Some(FolderMeasurement {
                    bytes: 1,
                    files: 1,
                    folders: 0
                });
                2
            ])
        });
        for epoch in 1..=2 {
            let result = results.try_recv().unwrap();
            assert_eq!(result.request_epoch, epoch);
            assert!(result.cancelled && result.summary.is_none() && !result.service_failure);
        }
        let result = results.try_recv().unwrap();
        assert_eq!(result.request_epoch, 3);
        assert!(!result.cancelled && result.summary.is_some());
        assert!(queue.next().is_none());
    });
}

#[test]
fn navigation_aborts_the_whole_exchange_without_requeueing_old_paths() {
    exercise([row(1), row(2)], |queue, results| {
        let generation = queue.generation;
        let (group, _) = queue.group(|_| true).unwrap();
        queue.resolve(group, |_, _, cancelled| {
            generation.fetch_add(1, Ordering::Release);
            assert!(cancelled());
            Err("cancelled".into())
        });
        assert!(results.try_recv().is_err());
        assert!(queue.next().is_none());
    });
}

#[test]
fn a_name_the_service_would_refuse_is_looked_up_alone_between_batches() {
    let mut odd = row(3);
    odd.0 = r"X:\Data\trailing.".into();
    let mut long = row(6);
    long.0 = format!(
        r"X:\Data\{}",
        "x".repeat(mtt_search_protocol::MAX_QUERY_TEXT_LEN)
    )
    .into();
    let input = [row(1), row(2), odd, row(4), row(5), long];
    exercise(input, |queue, _| {
        let epochs = |group: Vec<BatchSizeRequest>| group.iter().map(|r| r.2).collect::<Vec<_>>();
        let (first, _) = queue.group(|_| true).unwrap();
        assert_eq!(epochs(first), [1, 2]);
        let (alone, indexed) = queue.group(|_| true).unwrap();
        assert_eq!(epochs(alone), [3]);
        assert!(indexed);
        let (rest, _) = queue.group(|_| true).unwrap();
        assert_eq!(epochs(rest), [4, 5]);
        let (overlong, _) = queue.group(|_| true).unwrap();
        assert_eq!(epochs(overlong), [6]);
        assert!(queue.group(|_| true).is_none());
    });
}
