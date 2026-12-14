use super::*;

/// The service could not answer for the folder (busy, preparing, catching up).
fn fail(state: &mut FolderSizeState, path: &std::path::Path, now: Instant) -> Duration {
    state.batch_loading.insert(path.to_path_buf());
    state.schedule_revalidation_if_absent(path.to_path_buf(), now, true)
}

/// The service refused the folder itself (access denied, not found).
fn refuse(state: &mut FolderSizeState, path: &std::path::Path, now: Instant) -> Duration {
    state.batch_loading.insert(path.to_path_buf());
    state.schedule_revalidation_if_absent(path.to_path_buf(), now, false)
}

/// Lets the parked retry fire, as the message handler does at its deadline.
fn release(state: &mut FolderSizeState, now: Instant) {
    for (path, release_batch_loading) in state.take_expired_revalidations(now) {
        if release_batch_loading {
            state.batch_loading.remove(&path);
        }
    }
}

#[test]
fn repeated_refusals_back_off_up_to_a_minute() {
    let mut state = test_state();
    let path = PathBuf::from(r"C:\Data\Folder");
    let mut now = Instant::now();
    let mut delays = Vec::new();
    for _ in 0..8 {
        let delay = refuse(&mut state, &path, now);
        delays.push(delay.as_secs());
        now += delay;
        release(&mut state, now);
    }
    assert_eq!(delays, vec![3, 6, 12, 24, 48, 60, 60, 60]);
}

#[test]
fn service_failures_retry_at_least_every_ten_seconds() {
    let mut state = test_state();
    let path = PathBuf::from(r"C:\Data\Folder");
    let mut now = Instant::now();
    let mut delays = Vec::new();
    for _ in 0..5 {
        let delay = fail(&mut state, &path, now);
        delays.push(delay.as_secs());
        now += delay;
        release(&mut state, now);
    }
    assert_eq!(delays, vec![3, 6, 10, 10, 10]);
}

#[test]
fn success_and_navigation_restart_the_backoff() {
    let mut state = test_state();
    let path = PathBuf::from(r"C:\Data\Folder");
    let mut now = Instant::now();
    for _ in 0..3 {
        now += fail(&mut state, &path, now);
        release(&mut state, now);
    }
    state.clear_batch_failure(&path);
    assert_eq!(fail(&mut state, &path, now), Duration::from_secs(3));

    now += Duration::from_secs(3);
    release(&mut state, now);
    fail(&mut state, &path, now);
    state.cancel_batch();
    now += Duration::from_secs(60);
    release(&mut state, now);
    assert_eq!(fail(&mut state, &path, now), Duration::from_secs(3));
}

#[test]
fn parked_failures_are_not_in_flight_work() {
    let mut state = test_state();
    let parked = PathBuf::from(r"C:\Data\Parked");
    let running = PathBuf::from(r"C:\Data\Running");
    let now = Instant::now();

    fail(&mut state, &parked, now);
    assert!(
        !state.has_in_flight_batch_requests(),
        "a folder waiting for its retry does no work"
    );

    state.batch_loading.insert(running);
    assert!(state.has_in_flight_batch_requests());
}

#[test]
fn invalidation_of_a_running_query_still_counts_as_in_flight() {
    let mut state = test_state();
    let path = PathBuf::from(r"C:\Data\Folder");
    state.batch_loading.insert(path.clone());
    // A watcher revalidation does not park the request: it is still running.
    state.schedule_revalidation(path, Instant::now());
    assert!(state.has_in_flight_batch_requests());
}

#[test]
fn a_success_retries_parked_folders_of_the_same_volume_now() {
    let mut state = test_state();
    let same = PathBuf::from(r"C:\Data\Parked");
    let other = PathBuf::from(r"D:\Data\Parked");
    let mut now = Instant::now();
    // Back off far enough that the next retry is a long way off.
    for _ in 0..5 {
        now += fail(&mut state, &same, now);
        release(&mut state, now);
    }
    fail(&mut state, &same, now);
    fail(&mut state, &other, now);

    assert!(state.retry_parked_failures_on_volume(std::path::Path::new(r"c:\Data\Done"), now));
    let expired = state.take_expired_revalidations(now);
    assert_eq!(expired, vec![(same.clone(), true)]);
    assert!(!state.batch_loading.is_empty());

    // The streak is kept: failing again still waits the longest delay.
    state.batch_loading.remove(&same);
    assert_eq!(fail(&mut state, &same, now), Duration::from_secs(10));
}

#[test]
fn a_success_without_parked_failures_changes_nothing() {
    let mut state = test_state();
    let now = Instant::now();
    assert!(!state.retry_parked_failures_on_volume(std::path::Path::new(r"C:\Data"), now));
    assert_eq!(state.pending_revalidation_next_deadline, None);
}

#[test]
fn folders_refused_by_the_service_keep_their_backoff() {
    let mut state = test_state();
    let refused = PathBuf::from(r"C:\Data\Protected");
    let now = Instant::now();
    state.batch_loading.insert(refused.clone());
    // Access denied: the folder itself is refused, not the service busy.
    state.schedule_revalidation_if_absent(refused, now, false);

    assert!(!state.retry_parked_failures_on_volume(std::path::Path::new(r"C:\Data\Done"), now));
    assert!(state.take_expired_revalidations(now).is_empty());
}

#[test]
fn a_folder_parked_after_a_failure_does_not_block_the_panel() {
    let mut state = test_state();
    let (sender, _receiver) = std::sync::mpsc::channel();
    state.req_sender = sender;
    let parked = PathBuf::from(r"C:\Data\Parked");
    let changed = PathBuf::from(r"C:\Data\Changed");
    let now = Instant::now();
    fail(&mut state, &parked, now);
    state.cache_completed_panel_summary(changed.clone(), FolderContentSummary::complete(20, 2, 0));
    state.schedule_revalidation(changed.clone(), now);

    assert!(!state.awaits_revalidation(&parked));
    assert!(state.request_panel_refresh(parked.clone(), now));
    // The cached folder can keep showing its previous totals while settling.
    assert!(state.awaits_revalidation(&changed));
    assert!(!state.request_panel_refresh(changed, now));
}
