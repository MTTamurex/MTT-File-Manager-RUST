use super::*;

#[test]
fn delayed_notifications_cannot_shorten_the_latest_write_guard() {
    let caches = WriteCaches::default();
    let path = Path::new(r"D:\target\file.mp4");
    let now = Instant::now() + Duration::from_secs(180);
    caches.mark_activity(path, now, now);
    for delay in [6, 10, 180] {
        caches.mark_activity(path, now - Duration::from_secs(delay), now);
        assert_eq!(caches.baseline(path, now), Some(now));
    }
    let later = now + Duration::from_secs(1);
    let expiry = later + WRITE_ACTIVITY_STATE_TTL;
    caches.mark_activity(path, expiry, later);
    assert_eq!(caches.baseline(path, later), Some(later));
    assert_eq!(caches.baseline(path, expiry), Some(later));
    assert_eq!(caches.baseline(path, expiry + Duration::from_secs(1)), None);
}

#[test]
fn completion_preserves_activity_and_stability_observed_while_indexing() {
    let start = Instant::now();
    let cutoff = completion(start, 1);
    let later = completion(start, 2).recorded_at;
    let folder = PathBuf::from(r"D:\target\folder");
    let fresh = folder.join("fresh.mp4");
    let old = folder.join("old.mp4");
    let other = PathBuf::from(r"D:\target\other.mp4");
    for roots in [
        HashSet::from([folder.clone()]),
        HashSet::from([folder, fresh.clone()]),
    ] {
        let caches = WriteCaches::default();
        caches.mark_activity(&fresh, start, start);
        for (path, seen_at) in [(&fresh, later), (&old, cutoff.recorded_at), (&other, start)] {
            caches.mark_activity(path, seen_at, seen_at);
            caches.stability.lock().observe(
                path,
                FileStabilitySnapshot {
                    len: 0,
                    modified: UNIX_EPOCH,
                },
                seen_at,
                seen_at,
            );
        }

        caches.complete(roots.clone(), cutoff);
        assert_eq!(caches.baseline(&fresh, later), Some(later));
        assert_eq!(caches.baseline(&old, later), None);
        assert_eq!(caches.baseline(&other, later), Some(start));
        {
            let stability = caches.stability.lock();
            assert_eq!(stability.entries[&fresh].stable_since, later);
            assert!(!stability.entries.contains_key(&old));
            assert!(stability.entries.contains_key(&other));
        }
        // Explicit invalidation still clears the current guard.
        caches.clear_roots(&roots, None);
        assert_eq!(caches.baseline(&fresh, later), None);
        assert!(!caches.stability.lock().entries.contains_key(&fresh));
    }
}

#[test]
fn delayed_completion_preserves_new_writes_in_both_watcher_orders_and_filters_echoes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_owned();
    let [before, after, equal, old] =
        ["before.mp4", "after.mp4", "equal.mp4", "old.mp4"].map(|name| root.join(name));

    // Both changes fall strictly between worker completion and UI delivery.
    let step = Duration::from_secs(2);
    let seen_at = Instant::now() - step;
    let modified = SystemTime::now() - step;
    let completed_at = WriteCompletion {
        recorded_at: seen_at - step,
        completed_at_system: modified - step,
    };
    for (path, mtime) in [
        (&before, modified),
        (&after, modified),
        (&equal, completed_at.completed_at_system),
        (&old, completed_at.completed_at_system - step),
    ] {
        std::fs::File::create(path)
            .unwrap()
            .set_modified(mtime)
            .unwrap();
    }

    mark_recent_write_activity_at(&before, seen_at);
    mark_recent_write_activity_at(&equal, completed_at.recorded_at);
    completed_at.clear_write_activity(std::slice::from_ref(&root));
    mark_recent_write_activity_at(&after, seen_at);

    for path in [&before, &after] {
        assert_eq!(recent_write_activity_baseline(path), Some(seen_at));
        assert!(!covers_completed_write(path));
    }
    for path in [&equal, &old] {
        mark_recent_write_activity_at(path, seen_at);
        assert!(covers_completed_write(path));
        assert_eq!(recent_write_activity_baseline(path), None);
    }
    clear_write_activity_for_path(&root);
    CACHES.completed.lock().entries.remove(&root);
}

#[test]
fn an_older_batch_indexed_last_cannot_shorten_a_newer_completion() {
    let caches = WriteCaches::default();
    let start = Instant::now();
    let path = PathBuf::from(r"D:\target\file.mp4");
    let latest = completion(start, 10);
    caches.complete(HashSet::from([path.clone()]), latest);
    caches.complete(HashSet::from([path.clone()]), completion(start, 0));
    assert!(caches.covers(
        &path,
        || latest.recorded_at + COMPLETED_WRITE_STATE_TTL,
        || Some(latest.completed_at_system),
    ));
}

#[test]
fn late_completions_cannot_shorten_the_partial_prune_interval() {
    let start = Instant::now();
    let ttl = COMPLETED_WRITE_STATE_TTL.as_secs();
    let live = completion(start, 2 * ttl);
    let now = live.recorded_at;
    let path = Path::new("delayed.mp4");
    for delay in [ttl + 1, ttl - 1, 2 * ttl] {
        let caches = WriteCaches::default();
        let miss = |at| {
            assert!(!caches.covers(path, || at, || panic!("expired root triggered metadata")));
        };
        caches.complete(HashSet::from(["live.mp4".into()]), live);
        caches.complete(HashSet::from([path.into()]), completion(start, 0));
        miss(now);
        assert_eq!(caches.completed.lock().entries.len(), 1);

        // The worker deadline may already have passed or be just ahead.
        let late = completion(start, 2 * ttl - delay);
        caches.complete(HashSet::from([path.into()]), late);
        miss(now + PRUNE_INTERVAL - Duration::from_millis(2));
        assert_eq!(caches.completed.lock().entries.len(), 2, "delay={delay}");
        miss(now + PRUNE_INTERVAL);
        assert_eq!(caches.completed.lock().entries.len(), 1);
    }
}
