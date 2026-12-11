use super::*;
use crate::app::folder_size_state::tests::test_state;
use lru::LruCache;
use std::num::NonZeroUsize;

fn roomy_state() -> FolderSizeState {
    let mut state = test_state();
    state.display_size_cache = LruCache::new(NonZeroUsize::new(256).unwrap());
    state.batch_cache = LruCache::new(NonZeroUsize::new(256).unwrap());
    state
}

/// A settled size last checked at `at`, never refreshed for a background change.
fn settle(state: &mut FolderSizeState, path: &Path, at: Instant) {
    state.cache_completed_folder_size(path.to_path_buf(), 10);
    let value = state.display_size_cache.peek_mut(path).unwrap();
    value.checked_at = at;
}

fn start_probe(state: &mut FolderSizeState, folder: &Path, now: Instant) -> u32 {
    let (pending, threshold) = state.prepare_content_probe(folder, now).unwrap();
    state.content_probe_pending = Some(pending);
    threshold
}

#[test]
fn content_queries_are_bounded_to_confirmed_sizes_for_the_current_listing() {
    let mut state = test_state();
    for path in [
        "folder",
        "folder/child",
        "folder/child/nested",
        "other/child",
    ] {
        state.cache_completed_folder_size(PathBuf::from(path), 100);
    }
    state
        .batch_progress
        .insert(PathBuf::from("folder/partial"), 10);
    state.invalidate_calculated_folder_size(Path::new("folder/child"));
    let mut paths = state.content_probe_paths(Path::new("folder"));
    paths.sort();
    assert_eq!(
        paths,
        vec![PathBuf::from("folder"), PathBuf::from("folder/child")]
    );
    assert!(state.content_probe_paths(Path::new("unrelated")).is_empty());
}

#[test]
fn navigation_does_not_queue_another_probe_before_the_old_one_is_acknowledged() {
    let mut state = test_state();
    let pending = PathBuf::from("folder");
    state.content_probe_pending = Some(PendingContentProbe {
        path: pending.clone(),
        paths: Vec::new(),
        started: std::time::Instant::now(),
    });
    state.cancel_batch();
    assert_eq!(
        state.content_probe_pending.as_ref().map(|p| &p.path),
        Some(&pending)
    );
}

#[test]
fn query_size_never_exceeds_the_display_cache_capacity() {
    let mut state = test_state();
    for n in 0..100 {
        state.cache_completed_folder_size(PathBuf::from(format!("folder/child-{n}")), n);
    }
    assert_eq!(state.content_probe_paths(Path::new("folder")).len(), 8);
}

#[cfg(windows)]
#[test]
fn listing_matching_is_case_insensitive() {
    let mut state = test_state();
    state.cache_completed_folder_size(PathBuf::from(r"C:\Folder\Child"), 100);
    assert_eq!(state.content_probe_paths(Path::new(r"c:\folder")).len(), 1);
}

#[test]
fn failed_queries_keep_the_original_watermark_across_focus_changes() {
    let mut state = test_state();
    let folder = Path::new("folder");
    let child = folder.join("child");
    let baseline = Instant::now();
    settle(&mut state, &child, baseline);
    assert_eq!(
        start_probe(&mut state, folder, baseline + Duration::from_secs(30)),
        32
    );
    assert!(state
        .finish_content_probe(Path::new("other"), true, &[], baseline)
        .is_none());
    assert!(state
        .prepare_content_probe(Path::new("other"), baseline + Duration::from_secs(31))
        .is_none());
    assert!(state
        .finish_content_probe(folder, false, &[], baseline)
        .is_some());
    assert_eq!(
        state.display_size_cache.peek(&child).unwrap().checked_at,
        baseline
    );
    assert_eq!(
        start_probe(&mut state, folder, baseline + Duration::from_secs(60)),
        62
    );
}

#[test]
fn successful_queries_use_request_start_not_delayed_completion_time() {
    let mut state = test_state();
    let folder = Path::new("folder");
    let child = folder.join("child");
    state.cache_completed_folder_size(child.clone(), 10);
    let sent = Instant::now() + Duration::from_secs(30);
    start_probe(&mut state, folder, sent);
    assert!(state
        .finish_content_probe(folder, true, &[], sent)
        .is_some());
    assert_eq!(
        state.display_size_cache.peek(&child).unwrap().checked_at,
        sent
    );
    let (_, threshold) = state
        .prepare_content_probe(folder, sent + Duration::from_secs(20))
        .unwrap();
    assert_eq!(threshold, 22);
}

#[test]
fn delayed_ack_does_not_regress_a_newer_measurement_or_reinsert_evicted_paths() {
    let mut state = test_state();
    let folder = Path::new("folder");
    let child = folder.join("child");
    let sent = Instant::now();
    state.cache_completed_folder_size(child.clone(), 10);
    start_probe(&mut state, folder, sent);
    let newer = sent + Duration::from_secs(10);
    state
        .display_size_cache
        .peek_mut(&child)
        .unwrap()
        .checked_at = newer;
    assert!(state
        .finish_content_probe(folder, true, &[], sent)
        .is_some());
    assert_eq!(
        state.display_size_cache.peek(&child).unwrap().checked_at,
        newer
    );
    start_probe(&mut state, folder, newer);
    state.display_size_cache.pop(&child);
    assert!(state
        .finish_content_probe(folder, true, &[], newer)
        .is_some());
    assert!(state.display_size_cache.is_empty());
}

#[test]
fn the_threshold_never_exceeds_what_the_service_remembers() {
    let mut state = test_state();
    let folder = Path::new("folder");
    let now = Instant::now() + Duration::from_secs(3_600);
    settle(
        &mut state,
        &folder.join("recent"),
        now - Duration::from_secs(20),
    );
    settle(
        &mut state,
        &folder.join("old"),
        now - Duration::from_secs(1_800),
    );
    let (pending, threshold) = state.prepare_content_probe(folder, now).unwrap();
    assert_eq!(pending.paths, vec![folder.join("recent")]);
    assert_eq!(threshold, 22);
    assert!(threshold <= PATH_MODIFICATION_RETENTION_SECS);
}

#[test]
fn sizes_older_than_the_window_are_measured_again_once() {
    let mut state = test_state();
    let folder = Path::new("folder");
    let old = folder.join("old");
    let now = Instant::now() + Duration::from_secs(3_600);
    settle(&mut state, &old, now - Duration::from_secs(1_800));
    settle(
        &mut state,
        &folder.join("recent"),
        now - Duration::from_secs(20),
    );
    assert_eq!(state.unverifiable_sizes(folder, now), vec![old.clone()]);
    // Invalidated for a new measurement: no longer settled, not returned again.
    state.invalidate_calculated_folder_size(&old);
    assert!(state.unverifiable_sizes(folder, now).is_empty());
    assert!(state.content_probe_paths(folder).contains(&old));
}

#[test]
fn one_probe_names_at_most_the_protocol_limit_oldest_first() {
    let mut state = roomy_state();
    let folder = Path::new("folder");
    let now = Instant::now() + Duration::from_secs(3_600);
    for n in 0..100u64 {
        settle(
            &mut state,
            &folder.join(format!("child-{n}")),
            now - Duration::from_secs(100 + n),
        );
    }
    let (pending, threshold) = state.prepare_content_probe(folder, now).unwrap();
    assert_eq!(pending.paths.len(), MAX_CHECK_PATHS);
    assert_eq!(pending.paths[0], folder.join("child-99"));
    assert_eq!(threshold, 201);
    // Once answered, the next probe covers the folders left out.
    state.content_probe_pending = Some(pending);
    assert!(state.finish_content_probe(folder, true, &[], now).is_some());
    let (pending, _) = state
        .prepare_content_probe(folder, now + Duration::from_secs(3))
        .unwrap();
    assert!(pending.paths.contains(&folder.join("child-0")));
}

#[test]
fn folders_being_measured_are_not_probed() {
    let mut state = test_state();
    let folder = Path::new("folder");
    let child = folder.join("child");
    state.cache_completed_folder_size(child.clone(), 10);
    state.invalidate_calculated_folder_size(&child);
    assert!(state
        .prepare_content_probe(folder, Instant::now())
        .is_none());
}

#[test]
fn the_first_change_after_a_measurement_is_refreshed_at_once() {
    let mut state = test_state();
    let folder = Path::new("folder");
    let child = folder.join("child");
    let measured = Instant::now();
    // The folder was just opened and measured; then its contents change.
    settle(&mut state, &child, measured);
    let probe = measured + Duration::from_secs(3);
    start_probe(&mut state, folder, probe);
    let due = state
        .finish_content_probe(folder, true, std::slice::from_ref(&child), probe)
        .unwrap();
    assert_eq!(due, vec![child]);
}

#[test]
fn a_change_soon_after_a_background_refresh_waits_without_being_lost() {
    let mut state = test_state();
    let folder = Path::new("folder");
    let hot = folder.join("hot");
    let start = Instant::now();
    settle(&mut state, &hot, start);
    start_probe(&mut state, folder, start);
    let due = state
        .finish_content_probe(folder, true, std::slice::from_ref(&hot), start)
        .unwrap();
    assert_eq!(due, vec![hot.clone()]);
    // Measured again; the refresh time survives the new measurement.
    let measured = start + Duration::from_secs(4);
    settle(&mut state, &hot, measured);

    let again = measured + Duration::from_secs(3);
    start_probe(&mut state, folder, again);
    let due = state
        .finish_content_probe(folder, true, std::slice::from_ref(&hot), again)
        .unwrap();
    assert!(due.is_empty());
    // The watermark stays, so the next probe still covers the change.
    assert_eq!(
        state.display_size_cache.peek(&hot).unwrap().checked_at,
        measured
    );

    let later = start + BACKGROUND_REFRESH_MIN_INTERVAL;
    assert_eq!(start_probe(&mut state, folder, later), 13);
    let due = state
        .finish_content_probe(folder, true, std::slice::from_ref(&hot), later)
        .unwrap();
    assert_eq!(due, vec![hot]);
}

#[test]
fn a_change_long_after_the_last_measurement_is_refreshed_at_once() {
    let mut state = test_state();
    let folder = Path::new("folder");
    let quiet = folder.join("quiet");
    let measured = Instant::now();
    settle(&mut state, &quiet, measured);
    let probe = measured + Duration::from_secs(60);
    start_probe(&mut state, folder, probe);
    let due = state
        .finish_content_probe(folder, true, std::slice::from_ref(&quiet), probe)
        .unwrap();
    assert_eq!(due, vec![quiet]);
}

#[test]
fn a_result_is_checked_from_its_request_not_its_arrival() {
    let mut state = test_state();
    let folder = Path::new("folder");
    let child = folder.join("child");
    let requested = Instant::now() - Duration::from_secs(4);
    state.size_request_started.insert(child.clone(), requested);
    state.cache_completed_folder_size(child.clone(), 10);
    let value = *state.display_size_cache.peek(&child).unwrap();
    // A change made while the service was answering is still probed for.
    assert_eq!(value.checked_at, requested);
    assert!(state.size_request_started.is_empty());
    let (_, threshold) = state
        .prepare_content_probe(folder, requested + Duration::from_secs(5))
        .unwrap();
    assert_eq!(threshold, 7);
}

#[test]
fn a_leftover_request_time_is_not_trusted() {
    let mut state = test_state();
    let child = PathBuf::from("folder/child");
    // Skipped only when the clock started too recently to go back that far.
    let Some(leftover) = Instant::now().checked_sub(Duration::from_secs(1_200)) else {
        return;
    };
    state.size_request_started.insert(child.clone(), leftover);
    state.cache_completed_folder_size(child.clone(), 10);
    let value = state.display_size_cache.peek(&child).unwrap();
    // Otherwise the size would be unverifiable at once and measured forever.
    assert!(value.checked_at > leftover + Duration::from_secs(1_000));
    assert!(state
        .unverifiable_sizes(Path::new("folder"), Instant::now())
        .is_empty());
}

#[test]
fn a_folder_being_measured_is_never_due() {
    let mut state = test_state();
    let child = PathBuf::from("folder/child");
    let now = Instant::now();
    settle(&mut state, &child, now);
    assert!(state.background_refresh_due(&child, now));
    state.invalidate_calculated_folder_size(&child);
    assert!(!state.background_refresh_due(&child, now));
}

#[test]
fn a_panel_request_keeps_the_time_of_a_running_list_request_only() {
    let mut state = test_state();
    let (sender, _receiver) = std::sync::mpsc::channel();
    state.req_sender = sender;
    let child = PathBuf::from("folder/child");
    let earlier = Instant::now();
    let now = earlier + Duration::from_secs(5);

    state.batch_loading.insert(child.clone());
    state.size_request_started.insert(child.clone(), earlier);
    assert!(state.dispatch_request(child.clone(), 0, now));
    assert_eq!(state.size_request_started.get(&child), Some(&earlier));

    // Parked after a failure: nothing is running, so the panel's time counts.
    state.cancel_active_request(&child);
    state.schedule_revalidation_if_absent(child.clone(), now, false);
    let later = now + Duration::from_secs(5);
    assert!(state.dispatch_request(child.clone(), 0, later));
    assert_eq!(state.size_request_started.get(&child), Some(&later));
}

#[test]
fn leftover_request_times_are_pruned_even_without_invalidations() {
    let mut state = test_state();
    let now = Instant::now() + Duration::from_secs(10);
    state
        .size_request_started
        .insert(PathBuf::from("folder/child"), now);
    assert!(state.batch_invalidation_epoch.is_empty());
    assert!(state.should_prune_invalidation_epochs(now));
    state.prune_stale_invalidation_epochs(now);
    assert!(state.size_request_started.is_empty());
}

#[test]
fn an_ancestor_waits_only_while_measured_or_just_refreshed() {
    let mut state = test_state();
    let ancestor = PathBuf::from("folder");
    let now = Instant::now();
    let soon = now + Duration::from_secs(3);
    let later = now + BACKGROUND_REFRESH_MIN_INTERVAL;

    // Nothing cached and nothing running: invalidating is harmless.
    assert!(state.begin_ancestor_refresh(&ancestor, now));

    // Settled: the first refresh goes ahead, a repeat soon after waits.
    settle(&mut state, &ancestor, now);
    assert!(state.begin_ancestor_refresh(&ancestor, now));
    assert!(!state.begin_ancestor_refresh(&ancestor, soon));
    assert!(state.begin_ancestor_refresh(&ancestor, later));

    // Only the panel still holds it: it must not stay stale unseen.
    state.batch_cache.pop(&ancestor);
    state.cache.put(
        ancestor.clone(),
        crate::app::folder_size_state::FolderContentSummary::size_only(10),
    );
    assert!(state.begin_ancestor_refresh(&ancestor, later));

    state.loading.insert(ancestor.clone());
    assert!(!state.begin_ancestor_refresh(&ancestor, later));
    state.loading.remove(&ancestor);
    state.batch_loading.insert(ancestor.clone());
    assert!(!state.begin_ancestor_refresh(&ancestor, later));
    // Parked after a failure: nothing runs, so it is invalidated.
    state.schedule_revalidation_if_absent(ancestor.clone(), later, false);
    assert!(state.begin_ancestor_refresh(&ancestor, later));
}
