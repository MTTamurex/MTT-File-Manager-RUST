use super::*;

#[test]
fn folder_preview_file_write_survives_a_transient_sqlite_lock() {
    // Simulate a different window finishing its transaction just as SQLite
    // reports BUSY. A retry must publish the same pixels already sent to the UI.
    thread_local! {
        static BLOCKER: std::cell::RefCell<Option<Connection>> = const { std::cell::RefCell::new(None) };
    }
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let cover = folder.join("image.jpg");
    std::fs::write(&cover, b"image").unwrap();
    let cache = ThumbnailDiskCache::new(dir.path().join("cache")).unwrap();
    let mut source = FolderPreviewSource::capture(&folder, Some(&cover)).unwrap();
    source.cover_hash = Some(write_thumbnail(&cache, &cover, 10));
    assert!(write_preview(
        &cache,
        &folder,
        &source,
        Default::default(),
        16
    ));
    let other = Connection::open(cache.primary_database_path()).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    BLOCKER.set(Some(other));
    cache
        .writer
        .lock()
        .busy_handler(Some(|_| {
            BLOCKER.take();
            false
        }))
        .unwrap();
    let file = cache.begin_thumbnail_extraction(&cover);
    let result = cache.put_versioned(
        &cover,
        cover.metadata().unwrap().modified().unwrap(),
        512,
        &[255; 16],
        [2, 2],
        Some(&file),
    );
    assert!(BLOCKER.take().is_none());
    let committed = result.unwrap().unwrap();
    assert_ne!(Some(committed), source.cover_hash);
    assert_eq!(cache.folder_cover_version(&folder, &cover), Some(committed));
    assert!(cache.take_changed_covers().contains(&(folder, cover)));
}

#[test]
fn folder_preview_busy_retries_are_bounded_and_only_for_known_covers() {
    use crate::infrastructure::disk_cache::is_busy_write_error;

    thread_local! {
        static WAITS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let cover = folder.join("cover.jpg");
    let cache = ThumbnailDiskCache::new(dir.path().join("cache")).unwrap();
    let pending = cache.begin_cover_extraction(&cover, Default::default());
    assert!(cache.wait_for_cover_thumbnail(folder, &cover, &pending));
    let other = Connection::open(cache.primary_database_path()).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    cache
        .writer
        .lock()
        .busy_handler(Some(|_| {
            WAITS.set(WAITS.get() + 1);
            false
        }))
        .unwrap();
    for (path, waits) in [(folder.join("other.jpg"), 1), (cover.clone(), 4)] {
        let file = cache.begin_thumbnail_extraction(&path);
        let error = cache
            .put_versioned(
                &path,
                std::time::UNIX_EPOCH,
                512,
                &[255; 16],
                [2, 2],
                Some(&file),
            )
            .unwrap_err();
        assert!(is_busy_write_error(error.as_ref()));
        assert_eq!(WAITS.take(), waits);
        assert!(file.is_current() && pending.is_current());
        assert!(!cache.has_changed_covers());
    }
    other.execute_batch("ROLLBACK").unwrap();
    cache
        .put(&cover, std::time::UNIX_EPOCH, 512, &[255; 16], 2, 2)
        .unwrap();
    assert!(cache
        .take_changed_covers()
        .contains(&(folder.to_owned(), cover)));
}

#[test]
fn folder_preview_newer_file_pixels_win_in_either_writer_order() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let cover = folder.join("image.png");
    std::fs::write(&cover, b"image").unwrap();
    for newest_first in [false, true] {
        let cache = ThumbnailDiskCache::new_in_memory().unwrap();
        let mut source = FolderPreviewSource::capture(folder, Some(&cover)).unwrap();
        source.cover_hash = Some(write_thumbnail(&cache, &cover, 10));
        assert!(write_preview(
            &cache,
            folder,
            &source,
            Default::default(),
            16
        ));
        // Both workers have already sent their images to the grid. The second
        // read saw an edit while the first write was waiting for compression.
        let first = cache.begin_thumbnail_extraction(&cover);
        let second = cache.begin_thumbnail_extraction(&cover);
        let persist = |job: &ThumbnailExtraction, red: u8| {
            cache
                .put_versioned(
                    &cover,
                    std::time::UNIX_EPOCH + std::time::Duration::from_secs(red.into()),
                    512,
                    &[red, 32, 64, 255].repeat(16),
                    [4, 4],
                    Some(job),
                )
                .unwrap()
        };
        if !newest_first {
            assert!(persist(&first, 60).is_some());
            assert!(second.is_current());
        }
        let latest = persist(&second, 180).unwrap();
        assert!(persist(&first, 60).is_none());
        assert!(!first.is_current() && !second.is_current());
        assert_eq!(cache.get_latest(&cover).unwrap().modified_at, 180);
        assert_eq!(cache.folder_cover_version(folder, &cover), Some(latest));
        assert_eq!(
            cache.take_changed_covers(),
            HashSet::from([(folder.to_owned(), cover.clone())])
        );
    }
}

#[test]
fn folder_preview_pending_cover_tracks_only_active_work_and_bridges_the_first_composition() {
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let folder = Path::new("folder");
    let cover = folder.join("cover.png");
    let cancelled = cache.begin_cover_extraction(&cover, Default::default());
    assert!(cache.is_folder_cover(&cover));
    drop(cancelled);
    assert!(!cache.is_folder_cover(&cover));

    let extraction = cache.begin_cover_extraction(&cover, Default::default());
    let file = cache.begin_thumbnail_extraction(&cover);
    let write = |job: &ThumbnailExtraction, red| {
        cache
            .put_versioned(
                &cover,
                std::time::UNIX_EPOCH,
                512,
                &[red, 10, 20, 255].repeat(4),
                [2, 2],
                Some(job),
            )
            .unwrap()
            .unwrap()
    };
    write(&extraction, 10);
    assert!(!extraction.is_current() && file.is_current());
    assert!(!cache.has_changed_covers());
    assert!(cache.is_folder_cover(&cover));
    write(&file, 200);
    assert!(cache
        .take_changed_covers()
        .contains(&(folder.to_owned(), cover.clone())));
}

#[test]
fn folder_preview_self_write_cannot_hide_a_cancelled_job_or_a_newer_file_write() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let cover = folder.join("image.png");
    std::fs::write(&cover, b"image").unwrap();
    let modified = cover.metadata().unwrap().modified().unwrap();
    for cancel in [false, true] {
        let cache = ThumbnailDiskCache::new_in_memory().unwrap();
        let mut requests = FolderPreviewRequests::default();
        let job = cache.begin_cover_extraction(&cover, requests.begin(folder));
        assert!(cache.wait_for_cover_thumbnail(folder, &cover, &job));
        cache
            .put_versioned(&cover, modified, 512, &[255; 16], [2, 2], Some(&job))
            .unwrap()
            .unwrap();
        if cancel {
            requests.invalidate(folder);
        } else {
            write_thumbnail(&cache, &cover, 80);
        }
        assert_eq!(
            cache.take_changed_covers(),
            HashSet::from([(folder.to_owned(), cover.clone())])
        );
    }
}

#[test]
fn folder_preview_cached_thumbnail_stays_tracked_until_the_first_preview_write() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let cover = folder.join("cover.png");
    std::fs::write(&cover, b"image").unwrap();
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let first = write_thumbnail(&cache, &cover, 20);
    let stale = cache.begin_cover_extraction(&cover, Default::default());
    let current = write_thumbnail(&cache, &cover, 60);
    assert!(!cache.observe_cover_thumbnail(folder, &cover, first, &stale));
    assert!(!cache.is_folder_cover(&cover));
    let job = cache.begin_cover_extraction(&cover, Default::default());
    assert!(cache.observe_cover_thumbnail(folder, &cover, current, &job));
    drop(job);
    assert!(cache.is_folder_cover(&cover));
    write_thumbnail(&cache, &cover, 60);
    assert!(!cache.has_changed_covers());
    write_thumbnail(&cache, &cover, 180);
    assert_eq!(
        cache.take_changed_covers(),
        HashSet::from([(folder.to_owned(), cover)])
    );
}

#[test]
fn folder_preview_speculative_read_preserves_bounded_retries_and_first_commit_notification() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let cover = folder.join("cover.png");
    std::fs::write(&cover, b"image").unwrap();
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let mut source = FolderPreviewSource::capture(folder, Some(&cover)).unwrap();
    source.cover_hash = Some(write_thumbnail(&cache, &cover, 30));
    assert!(write_preview(
        &cache,
        folder,
        &source,
        Default::default(),
        16
    ));
    cache.remove_cache_for_path(&cover);
    let metadata = cover.metadata().unwrap();
    let modified = metadata.modified().unwrap();
    let first = ThumbnailSource::from_metadata(&metadata, modified);
    let edited = ThumbnailSource {
        modified: modified + std::time::Duration::from_millis(1),
        ..first
    };
    let replaced = ThumbnailSource {
        size: Some(metadata.len() + 1),
        ..edited
    };
    for version in [first, edited, replaced] {
        for expected in [true, true, true, false, false] {
            let pending = cache.begin_cover_extraction(&cover, Default::default());
            assert!(cache.wait_for_cover_thumbnail(folder, &cover, &pending));
            assert!(cache
                .get_folder_preview_snapshot(folder, 16, Default::default(), Some(&cover))
                .is_some());
            assert_eq!(cache.retry_waiting_cover(&cover, version), expected);
        }
    }
    // Even the same bytes must wake a placeholder that has no real pixels.
    write_thumbnail(&cache, &cover, 30);
    assert_eq!(
        cache.take_changed_covers(),
        HashSet::from([(folder.to_owned(), cover.clone())])
    );
    write_thumbnail(&cache, &cover, 30);
    assert!(!cache.has_changed_covers());
}

#[test]
fn folder_preview_late_disk_invalidation_keeps_tracking_the_composed_cover() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let cover = folder.join("cover.png");
    std::fs::write(&cover, b"image").unwrap();
    let db = dir.path().join("cache");
    for (reopen, defer) in [(false, false), (true, false), (true, true)] {
        let mut cache = ThumbnailDiskCache::new(db.clone()).unwrap();
        let mut source = FolderPreviewSource::capture(&folder, Some(&cover)).unwrap();
        source.cover_hash = Some(write_thumbnail(&cache, &cover, 30));
        assert!(write_preview(
            &cache,
            &folder,
            &source,
            Default::default(),
            16
        ));
        if reopen {
            drop(cache);
            cache = ThumbnailDiskCache::new(db.clone()).unwrap();
            let snapshot = cache
                .get_folder_preview_snapshot(&folder, 16, Default::default(), Some(&cover))
                .unwrap();
            assert_eq!(snapshot.cover_hash, source.cover_hash);
        }

        // The invalidation worker can finish after a freshly composed or
        // restored preview is already on screen. Force the deferred case
        // without depending on a parallel test holding the clear gate.
        let gate = defer.then(crate::infrastructure::disk_cache::write_gate::exclusive);
        cache.remove_folder_preview_cache(&folder);
        drop(gate);
        if defer {
            assert!(cache.folder_preview_removal_pending(&folder));
        }
        assert!(cache.get_folder_preview_cache(&folder, 16).is_none());
        assert_eq!(cache.folder_cover_version(&folder, &cover), None);
        write_thumbnail(&cache, &cover, 30);
        assert!(!cache.has_changed_covers());
        write_thumbnail(&cache, &cover, 180);
        assert_eq!(
            cache.take_changed_covers(),
            HashSet::from([(folder.clone(), cover.clone())])
        );
        write_thumbnail(&cache, &cover, 180);
        assert!(!cache.has_changed_covers());
    }
}
