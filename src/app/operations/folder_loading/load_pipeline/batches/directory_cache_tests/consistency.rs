use super::{
    assert_end, directory_path, entry, fast_paths, job, load, optimized_tiers, subscribe,
    tier3_fallback, Batches, FileEntry, FolderLoadJob, FolderLoadLane, IndexedFile, Ordering,
    Receiver, SyncStatus,
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_PINNED;

fn other_panel(first: &FolderLoadJob) -> (FolderLoadJob, Receiver) {
    let (mut second, receiver) = job(false);
    second.lane = FolderLoadLane::RightPanel;
    second.my_gen = 2;
    second.gen_clone.store(2, Ordering::Relaxed);
    second.current_path.clone_from(&first.current_path);
    second.directory_cache = first.directory_cache.clone();
    second.directory_dirty_registry = first.directory_dirty_registry.clone();
    second.directory_index_opt = first.directory_index_opt.clone();
    subscribe(&mut second);
    (second, receiver)
}

fn publish_one(job: &FolderLoadJob, id: usize) {
    let scan = load(job);
    let mut batches = Batches::disk(&scan, Some(1));
    assert!(batches.push(entry(id)));
    batches.finish();
}

fn assert_published(job: &FolderLoadJob, id: u64) {
    let path = directory_path(&job.current_path);
    let cached = job.directory_cache.get(&path).unwrap();
    let index = job.directory_index_opt.as_ref().unwrap();
    let (_, rows) = index.get_directory(&path).unwrap();
    assert_eq!(cached.len(), 1);
    assert_eq!(rows.len(), 1);
    assert_eq!((cached[0].size, rows[0].size), (id, id));
}

#[test]
fn queued_panel_cannot_replace_a_newer_scan_after_its_worker_exits() {
    let (first, _receiver) = job(true);
    {
        let (second, _receiver) = other_panel(&first);
        publish_one(&second, 42);
    }
    publish_one(&first, 1);
    assert_published(&first, 42);
}

#[test]
fn late_scan_through_a_namespace_alias_cannot_overwrite_the_newer_listing() {
    for (earlier, later) in [
        (r"\\?\C:\Data", r"C:\Data"),
        (r"\\server\share\Data", r"\\?\UNC\server\share\Data"),
    ] {
        let (mut first, _first_receiver) = job(true);
        first.current_path = earlier.into();
        subscribe(&mut first);
        let old = load(&first);
        let mut late = Batches::disk(&old, Some(1));
        let mut stale = entry(1);
        stale.path = old.path.join(&stale.name);
        assert!(late.send(vec![stale]));
        assert!(late.listing.is_some());

        let (mut second, _second_receiver) = other_panel(&first);
        second.current_path = later.into();
        subscribe(&mut second);
        let current = load(&second);
        let mut fresh = Batches::disk(&current, Some(1));
        assert!(fresh.push_disk_entry("file1.txt".into(), 0, 42, 201, Some(101), false));
        fresh.finish();
        late.finish();

        assert_published(&second, 42);
        assert!(old.read_memory().is_none());
        let (entries, _, _) = current.read_memory().unwrap();
        assert_eq!(
            entries[0].path.as_os_str(),
            current.path.join("file1.txt").as_os_str()
        );
        assert_eq!(first.directory_cache.stats(), (1, 1));
        first.directory_cache.invalidate(&old.path);
        assert!(current.read_memory().is_none());
    }
}

#[test]
fn alias_event_and_republication_retire_the_cached_spelling_even_at_the_same_mtime() {
    for (cached, watched) in [
        (r"\\?\C:\Data", r"C:\Data"),
        (r"\\?\UNC\server\share\Data", r"\\server\share\Data"),
    ] {
        let (mut first, _first_receiver) = job(true);
        first.current_path = cached.into();
        subscribe(&mut first);
        let old = load(&first);
        let mut previous = Batches::disk(&old, Some(1));
        assert!(previous.push_disk_entry("file.txt".into(), 0, 1, 201, Some(101), false));
        previous.finish();
        let (entries, _, revision) = old.read_memory().unwrap();

        let event = directory_path(watched);
        first.directory_dirty_registry.mark_dirty(&event);
        first.directory_cache.invalidate(&event);
        assert!(first.directory_cache.get(&old.path).is_none());
        assert!(!old.can_replay(revision));

        let (mut second, _second_receiver) = other_panel(&first);
        second.current_path = watched.into();
        subscribe(&mut second);
        let current = load(&second);
        let mut fresh = Batches::disk(&current, Some(1));
        assert!(fresh.push_disk_entry(
            "file.txt".into(),
            0,
            42,
            entries[0].modified,
            Some(101),
            false
        ));
        fresh.finish();
        assert!(first.directory_dirty_registry.is_empty());
        assert_published(&second, 42);

        // A new request has no dirty observation to mask a stale cache hit.
        subscribe(&mut first);
        let next = load(&first);
        assert!(next.can_reuse_listing());
        assert!(next.read_memory().is_none());
        assert!(next.read_index().is_none());
        assert_eq!(first.directory_cache.stats(), (1, 1));
    }
}

#[test]
fn removal_acknowledged_while_queued_rejects_a_descendant_publication() {
    let (mut job, receiver) = job(true);
    let root = directory_path(&job.current_path);
    job.current_path = root.join("child").to_string_lossy().into_owned();
    subscribe(&mut job);
    let version = job.directory_dirty_registry.mark_dirty_recursive(&root);
    assert!(job
        .directory_dirty_registry
        .clear_dirty_if_version(&root, Some(version)));
    let scan = load(&job);
    let mut batches = Batches::disk(&scan, Some(1));
    assert!(batches.listing.is_none());
    assert!(batches.push(entry(1)));
    batches.finish();
    assert_eq!(receiver.try_recv().unwrap().1.len(), 1);
    assert_end(&receiver);
    assert_eq!(job.directory_cache.stats(), (0, 0));
    assert_eq!(job.directory_index_opt.unwrap().stats(), Some((0, 0)));
}

#[test]
fn validation_can_only_evict_the_snapshot_it_checked() {
    let (first, _first_receiver) = job(true);
    let (second, _second_receiver) = other_panel(&first);
    let reader = load(&second);
    first
        .directory_cache
        .put(reader.path.clone(), vec![entry(1)]);
    let (_, _, revision) = reader.read_memory().unwrap();
    publish_one(&first, 42);
    assert!(!reader.can_replay(revision));
    reader.invalidate_stale(revision, true);
    assert_published(&second, 42);
}

#[test]
fn acknowledging_the_same_change_does_not_discard_a_newer_scan() {
    let (mut first, _first_receiver) = job(true);
    let path = directory_path(&first.current_path);
    first.directory_dirty_registry.mark_dirty(&path);
    subscribe(&mut first);
    let (second, _second_receiver) = other_panel(&first);
    let newer = load(&second);
    let mut batches = Batches::disk(&newer, Some(1));
    assert!(batches.push(entry(42)));
    publish_one(&first, 1);
    assert!(!first.directory_dirty_registry.is_dirty(&path));
    batches.finish();
    assert_published(&second, 42);
}

#[test]
fn index_replay_neither_reverts_nor_suppresses_a_concurrent_disk_refresh() {
    for replay_first in [false, true] {
        let (mut first, _first_receiver) = job(true);
        first.force_refresh = true;
        let (second, _second_receiver) = other_panel(&first);
        let disk = load(&first);
        let reader = load(&second);
        let file = entry(1);
        let index = first.directory_index_opt.as_ref().unwrap();
        index
            .put_directory(
                &disk.path,
                &[IndexedFile {
                    name: file.name.clone(),
                    size: file.size,
                    modified: file.modified,
                    is_dir: false,
                    created: file.created.unwrap(),
                }],
                0,
            )
            .unwrap();
        let mut refresh = Batches::disk(&disk, Some(1));
        assert!(refresh.push(entry(42)));
        let (_, rows, revision) = reader.read_index().unwrap();
        let mut replay = Batches::indexed(&reader, rows.len(), revision);
        // Switch workers between the last batch and the end marker.
        assert!(replay.send(vec![file]));
        if replay_first {
            replay.finish();
            refresh.finish();
        } else {
            refresh.finish();
            replay.finish();
        }
        assert_published(&first, 42);
    }
}

#[test]
fn hidden_scan_retires_the_previous_visible_only_index() {
    let (first, _first_receiver) = job(true);
    publish_one(&first, 1);
    let (mut second, _second_receiver) = other_panel(&first);
    second.show_hidden = true;
    publish_one(&second, 42);
    let scan = load(&second);
    assert!(first
        .directory_index_opt
        .as_ref()
        .unwrap()
        .get_directory(&scan.path)
        .is_none());
    assert_eq!(first.directory_cache.get(&scan.path).unwrap()[0].size, 42);
}

#[test]
fn losing_the_receiver_before_completion_keeps_the_previous_listing() {
    let (first, _first_receiver) = job(true);
    publish_one(&first, 42);
    let (mut second, receiver) = other_panel(&first);
    second.show_hidden = true;
    let scan = load(&second);
    let mut batches = Batches::disk(&scan, None);
    assert!(batches.send(vec![entry(1)]));
    drop(receiver);
    batches.finish();
    assert_published(&first, 42);
}

#[test]
fn both_memory_lookups_respect_visibility_and_reliable_scan_policy() {
    let folder = tempfile::tempdir().unwrap();
    for (cached_hidden, requested_hidden, mut reliable) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let (mut first, _first_receiver) = job(false);
        first.current_path = folder.path().to_string_lossy().into_owned();
        first.show_hidden = cached_hidden;
        subscribe(&mut first);
        let scan = load(&first);
        let mut batches = Batches::disk(&scan, Some(1));
        let mut file = entry(1);
        file.is_hidden = cached_hidden;
        assert!(batches.push(file));
        batches.finish();
        let (mut second, receiver) = other_panel(&first);
        second.show_hidden = requested_hidden;
        let next = load(&second);
        assert!(!fast_paths::try_handle_fast_paths(&next, &mut reliable));
        assert!(receiver.try_recv().is_err());
    }
}

#[test]
fn prefetched_archives_are_navigable_on_the_first_memory_hit() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("file.zip");
    std::fs::write(&path, b"data").unwrap();
    let (mut job, receiver) = job(false);
    job.current_path = folder.path().to_string_lossy().into_owned();
    subscribe(&mut job);
    let scan = load(&job);
    job.directory_cache
        .put(scan.path.clone(), vec![FileEntry::from_path(path, false)]);
    let before = job.directory_cache.get(&scan.path).unwrap();
    assert!(fast_paths::try_handle_fast_paths(&scan, &mut false));
    let (_, entries) = receiver.try_recv().unwrap();
    assert!(entries[0].is_dir);
    assert_eq!(entries[0].size, 4);
    assert_end(&receiver);
    let after = job.directory_cache.get(&scan.path).unwrap();
    assert!(std::sync::Arc::ptr_eq(&before, &after));
    assert!(after[0].is_dir);
}

#[test]
fn cloud_listings_require_sync_metadata_and_timeout_protected_enumeration() {
    let folder = tempfile::tempdir().unwrap();
    let (mut job, receiver) = job(true);
    job.current_path = folder.path().to_string_lossy().into_owned();
    subscribe(&mut job);
    let mut scan = load(&job);
    scan.view.cloud = true;
    job.directory_cache.put(scan.path.clone(), Vec::new());
    assert!(scan.read_memory().is_none());
    job.directory_cache.put(scan.path.clone(), vec![entry(1)]);
    assert!(!fast_paths::try_handle_fast_paths(&scan, &mut false));
    assert!(!optimized_tiers::try_handle_optimized_tiers(&scan));
    assert!(receiver.try_recv().is_err());
    tier3_fallback::send_onedrive_entries(
        &scan,
        vec![("file.txt".into(), FILE_ATTRIBUTE_PINNED.0, 4, 2, Some(1))],
    );
    assert_eq!(
        receiver.try_recv().unwrap().1[0].sync_status,
        SyncStatus::Pinned
    );
    assert_end(&receiver);
    let (cached, _, _) = scan.read_memory().unwrap();
    assert_eq!(cached[0].sync_status, SyncStatus::Pinned);
    assert!(scan.read_index().is_none());
    assert!(load(&job).read_memory().is_none());
}
