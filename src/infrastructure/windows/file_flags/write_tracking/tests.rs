use super::*;
use std::time::UNIX_EPOCH;

mod ordering;

fn completion(start: Instant, seconds: u64) -> WriteCompletion {
    let offset = Duration::from_secs(seconds);
    WriteCompletion {
        completed_at_system: UNIX_EPOCH + offset,
        recorded_at: start + offset,
    }
}

#[test]
fn indexed_roots_match_component_prefixes() {
    let cases = [
        "",
        r"C:",
        r"C:\",
        r"C:\folder",
        r"C:/folder/./child/",
        r"C:\folder\child\file.txt",
        r"C:\folder-other\file.txt",
        r"C:\Folder\file.txt",
        r"D:\folder\child",
        r"folder",
        r"folder\child",
        r"\\server\share",
        r"\\server\share\folder\file.txt",
        r"\\?\C:\folder",
        r"\\?\C:\folder\file.txt",
    ];
    for root in cases.map(Path::new) {
        let roots = HashSet::from([root.to_path_buf()]);
        for path in cases.map(Path::new) {
            assert_eq!(
                any_matching_root(path, |key| roots.contains(key)),
                path.starts_with(root),
                "path={path:?}, root={root:?}"
            );
        }
    }
}

#[test]
fn partial_batch_only_clears_and_remembers_reported_files_and_subtrees() {
    let caches = WriteCaches::default();
    let now = Instant::now();
    let paths = [
        (r"D:\target\file.mp4", true),
        (r"D:\target\file.mp4.bak", false),
        (r"D:\target\folder", true),
        (r"D:\target\folder\nested\file.mp4", true),
        (r"D:\target\folder-other\file.mp4", false),
        (r"D:\target\partial\published.mp4", true),
        (r"D:\target\partial\skipped.mp4", false),
        (r"D:\target\partial", false),
    ];
    for (path, _) in paths {
        caches.activity.lock().entries.insert(path.into(), now);
        caches.stability.lock().observe(
            Path::new(path),
            FileStabilitySnapshot {
                len: 0,
                modified: UNIX_EPOCH,
            },
            now,
            now,
        );
    }

    caches.clear_roots(&HashSet::new(), None);
    assert_eq!(caches.activity.lock().entries.len(), paths.len());
    assert_eq!(caches.stability.lock().entries.len(), paths.len());

    let roots = HashSet::from([
        PathBuf::from(r"D:\target\file.mp4"),
        PathBuf::from(r"D:\target\folder"),
        PathBuf::from(r"D:\target\partial\published.mp4"),
        PathBuf::from(r"D:\target\file.mp4"),
    ]);
    caches.complete(roots, completion(now, 0));
    for (path, covered) in paths {
        let path = Path::new(path);
        assert_eq!(caches.activity.lock().entries.contains_key(path), !covered);
        assert_eq!(caches.stability.lock().entries.contains_key(path), !covered);
        assert_eq!(caches.covers(path, || now, || Some(UNIX_EPOCH)), covered);
    }
}

#[test]
fn metadata_is_only_read_for_live_matches_and_without_the_lock() {
    let caches = WriteCaches::default();
    let start = Instant::now();
    let root = PathBuf::from(r"D:\target\folder");
    let file = root.join("file.mp4");
    let unexpected = || panic!("metadata requested without a live root");
    assert!(!caches.covers(&file, || start, unexpected));
    caches.remember(HashSet::from([root]), completion(start, 0));
    let sibling = Path::new(r"D:\target\folder-other\file.mp4");
    assert!(!caches.covers(sibling, || start, unexpected));
    assert!(!caches.covers(&file, || start, || None));

    let now = std::cell::Cell::new(start);
    assert!(!caches.covers(
        &file,
        || now.get(),
        || {
            assert!(caches.completed.try_lock().is_some());
            // A slow metadata read finishes after the root expires.
            now.set(start + COMPLETED_WRITE_STATE_TTL + Duration::from_secs(1));
            Some(UNIX_EPOCH)
        },
    ));
    assert!(now.get() > start);
    assert!(!caches.covers(&file, || now.get(), unexpected));
}

#[test]
fn overlapping_completions_check_each_timestamp_and_ttl() {
    let caches = WriteCaches::default();
    let start = Instant::now();
    let parent = PathBuf::from(r"D:\target\folder");
    let child = parent.join("nested");
    let file = child.join("file.mp4");
    let sibling = parent.join("other.mp4");
    let first = completion(start, 0);
    let second = completion(start, 10);
    let third = completion(start, COMPLETED_WRITE_STATE_TTL.as_secs() + 2);
    caches.remember(HashSet::from([child.clone()]), first);
    caches.remember(HashSet::from([parent.clone()]), second);
    let covers = |path: &Path, modified, now| caches.covers(path, || now, || Some(modified));

    // The nearer root is too old, then expired. The parent still covers the file.
    let modified = second.completed_at_system;
    assert!(covers(&file, modified, second.recorded_at));
    let first_expired = start + COMPLETED_WRITE_STATE_TTL + Duration::from_secs(1);
    assert!(covers(&file, modified, first_expired));
    assert!(!caches.completed.lock().entries.contains_key(&child));

    caches.remember(HashSet::from([child]), third);
    assert!(covers(&file, third.completed_at_system, third.recorded_at));
    assert!(!covers(
        &sibling,
        third.completed_at_system,
        third.recorded_at
    ));
    assert!(!covers(
        &file,
        third.completed_at_system + Duration::from_secs(1),
        third.recorded_at,
    ));

    // No second sweep while closely spaced batches expire. The expired
    // parent must still be ignored before probing the sibling's metadata.
    let boundary = second.recorded_at + COMPLETED_WRITE_STATE_TTL;
    assert!(covers(&sibling, modified, boundary));
    assert!(!caches.covers(
        &sibling,
        || boundary + Duration::from_secs(1),
        || panic!("expired parent triggered metadata"),
    ));
    assert!(caches.completed.lock().entries.contains_key(&parent));
    assert!(covers(
        &file,
        third.completed_at_system,
        boundary + PRUNE_INTERVAL
    ));
    assert!(!caches.completed.lock().entries.contains_key(&parent));
}

#[test]
fn first_unrelated_lookup_after_idle_releases_the_entire_completed_batch() {
    let caches = WriteCaches::default();
    let start = Instant::now();
    let count = WRITE_ACTIVITY_STATE_CAP + 1;
    let roots: HashSet<_> = (0..count)
        .map(|n| PathBuf::from(format!(r"D:\target\file-{n}.mp4")))
        .collect();
    caches
        .activity
        .lock()
        .entries
        .extend(roots.iter().cloned().map(|path| (path, start)));
    caches.remember(roots, completion(start, 0));
    let file = Path::new(r"D:\target\file-0.mp4");
    let expired = start + COMPLETED_WRITE_STATE_TTL + Duration::from_secs(1);
    assert_eq!(
        caches.baseline(file, start + WRITE_ACTIVITY_STATE_TTL),
        Some(start)
    );
    assert_eq!(caches.baseline(file, expired), None);
    assert_eq!(caches.activity.lock().entries.len(), count - 1);
    let boundary = start + COMPLETED_WRITE_STATE_TTL;
    assert!(caches.covers(file, || boundary, || Some(UNIX_EPOCH)));
    assert_eq!(caches.completed.lock().entries.len(), count);

    assert!(!caches.covers(
        Path::new(r"D:\other\file.mp4"),
        || expired,
        || panic!("unrelated path triggered metadata"),
    ));
    let cache = caches.completed.lock();
    assert!(cache.entries.is_empty());
    assert_eq!(cache.entries.capacity(), 0);
    assert!(cache.expiry.is_none());
}

#[test]
fn live_batches_do_not_trigger_full_pruning_on_every_insert() {
    let start = Instant::now();
    let mut cache = PathCache::default();
    let ttl = WRITE_ACTIVITY_STATE_TTL;
    let now = start + ttl;
    cache.entries.insert("old.mp4".into(), start);
    cache.entries.insert("new.mp4".into(), now);
    cache.prune_if_due(now, 1, ttl, |t| *t);
    assert_eq!(cache.entries.len(), 2);
    for _ in 0..128 {
        cache.prune_if_due(now + Duration::from_secs(1), 1, ttl, |_| {
            panic!("repeated full scan")
        });
    }
    cache.prune_if_due(now + PRUNE_INTERVAL, 1, ttl, |t| *t);
    assert_eq!(cache.entries.len(), 1);
    assert!(cache.entries.contains_key(Path::new("new.mp4")));
}

#[test]
fn stability_resets_on_changes_and_expires_between_sweeps() {
    let start = Instant::now();
    let mut cache = PathCache::default();
    let file = Path::new("file-0.mp4");
    let mut snapshot = FileStabilitySnapshot {
        len: 1,
        modified: UNIX_EPOCH,
    };
    let baseline = start + Duration::from_secs(1);
    let observed = start + Duration::from_secs(2);
    cache.observe(file, snapshot, start, start);
    for n in 1..=STABILITY_STATE_CAP {
        cache.observe(
            Path::new(&format!("file-{n}.mp4")),
            snapshot,
            observed,
            observed,
        );
    }
    assert_eq!(cache.observe(file, snapshot, baseline, observed), baseline);
    snapshot.len += 1;
    assert_eq!(cache.observe(file, snapshot, baseline, observed), observed);
    assert_eq!(cache.last_prune, None);

    let boundary = observed + STABILITY_STATE_TTL;
    cache.prune_if_due(boundary, STABILITY_STATE_CAP, STABILITY_STATE_TTL, |s| {
        s.last_seen
    });
    assert_eq!(cache.entries.len(), STABILITY_STATE_CAP + 1);
    let now = boundary + Duration::from_secs(1);
    snapshot.modified = UNIX_EPOCH + Duration::from_secs(1);
    assert_eq!(cache.observe(file, snapshot, boundary, now), boundary);
    assert_eq!(cache.last_prune, Some(boundary));
}

fn batch_miss_probes(entries: usize, destinations: usize) -> (usize, usize) {
    let caches = WriteCaches::default();
    let now = Instant::now();
    let misses: Vec<_> = (0..entries)
        .map(|n| PathBuf::from(format!(r"D:\other\file-{n}.mp4")))
        .collect();
    let roots = (0..destinations)
        .map(|n| PathBuf::from(format!(r"D:\target\file-{n}.mp4")))
        .collect();
    let snapshot = FileStabilitySnapshot {
        len: 0,
        modified: UNIX_EPOCH,
    };
    for path in &misses {
        caches.activity.lock().entries.insert(path.clone(), now);
        caches.stability.lock().observe(path, snapshot, now, now);
    }
    ROOT_PROBES.set(0);
    caches.complete(roots, completion(now, 0));
    let clearing = ROOT_PROBES.replace(0);
    for path in &misses {
        assert!(!caches.covers(path, || now, || panic!("miss triggered metadata")));
    }
    let querying = ROOT_PROBES.replace(0);
    assert_eq!(caches.activity.lock().entries.len(), entries);
    assert_eq!(caches.stability.lock().entries.len(), entries);
    assert_eq!(caches.completed.lock().entries.len(), destinations);
    eprintln!("{destinations} roots, {entries} misses: {clearing} probes clearing both caches, {querying} querying, 0 metadata reads");
    (clearing, querying)
}

#[test]
fn batch_miss_probes_depend_on_depth_not_destination_count() {
    for count in [512, 4096, 16384] {
        assert_eq!(batch_miss_probes(1024, count), (10240, 5120));
    }
}

#[test]
fn doubling_entries_and_roots_doubles_the_number_of_probes() {
    let (clearing, querying) = batch_miss_probes(2048, 2048);
    assert_eq!(batch_miss_probes(4096, 4096), (2 * clearing, 2 * querying));
}

#[test]
fn completed_copy_root_records_post_completion_write_activity() {
    use super::super::{classify_file_read_safety, is_file_unsafe_to_read_fast, FileReadSafety};
    use std::io::Write;

    let dir = tempfile::tempdir().expect("create temp dir");
    let root = dir.path().join("copied");
    std::fs::create_dir_all(&root).expect("create copied folder");
    let path = root.join("video.mp4");
    std::fs::write(&path, b"not real media").expect("write media file");
    clear_write_activity_after_completed_file_operation(std::slice::from_ref(&root));
    CACHES
        .completed
        .lock()
        .entries
        .get_mut(&root)
        .expect("completed root is remembered")
        .completed_at_system = UNIX_EPOCH;
    {
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("open media file");
        file.write_all(b"new bytes").expect("append media file");
    }
    mark_recent_write_activity(&path);
    assert!(is_file_unsafe_to_read_fast(&path));
    assert_eq!(
        classify_file_read_safety(&path),
        FileReadSafety::RecentlyChanging
    );
    clear_write_activity_for_path(&root);
    CACHES.completed.lock().entries.remove(&root);
}
