use super::*;

#[test]
fn folder_preview_rename_before_first_write_rejects_both_old_destination_jobs() {
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let cover = Path::new("folder/image.jpg");
    let pending = [
        cache.begin_thumbnail_extraction(cover),
        cache.begin_cover_extraction(cover, Default::default()),
    ];
    cache.rename_cache_entry(Path::new("folder/replacement.jpg"), cover);
    for job in pending {
        assert!(cache
            .put_versioned(
                cover,
                std::time::UNIX_EPOCH,
                512,
                &[255; 16],
                [2, 2],
                Some(&job),
            )
            .unwrap()
            .is_none());
    }
    assert!(cache.get_latest(cover).is_none());
    assert!(!cache.has_changed_covers());
    assert!(cache.begin_thumbnail_extraction(cover).is_current());
}

#[test]
fn folder_preview_invalidating_a_directory_cancels_only_its_descendant_extractions() {
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let folder = Path::new("folder");
    let cover = folder.join("child").join("image.jpg");
    let sibling = cache.begin_thumbnail_extraction(Path::new("folder-other/image.jpg"));
    for rename in [false, true] {
        let file_job = cache.begin_thumbnail_extraction(&cover);
        let cover_job = cache.begin_cover_extraction(&cover, Default::default());
        if rename {
            cache.rename_cache_entry(folder, Path::new("renamed"));
        } else {
            cache.remove_cache_for_path(folder);
        }
        assert!(!file_job.is_current() && !cover_job.is_current());
        assert!(sibling.is_current());
    }
}

#[test]
fn folder_preview_refresh_removes_the_actual_verbatim_thumbnail_after_a_rename() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().canonicalize().unwrap();
    let old = folder.join("before.png");
    let cover = folder.join("cover.png");
    std::fs::write(&old, b"image").unwrap();
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    write_thumbnail(&cache, &old, 20);
    cache.remove_cache_for_path(&old);
    assert!(cache.get_latest(&old).is_none());
    write_thumbnail(&cache, &old, 40);
    cache.rename_cache_entry(&old, &cover);
    assert!(cache.get_latest(&cover).is_some());
    cache.remove_cache_for_path(&cover);
    assert!(cache.get_latest(&cover).is_none());
}

#[test]
fn folder_preview_rename_replacing_a_cover_publishes_only_committed_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let old = folder.join("replacement.png");
    let new = folder.join("cover.png");
    std::fs::write(&old, b"image").unwrap();
    std::fs::write(&new, b"image").unwrap();
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    write_thumbnail(&cache, &old, 180);
    write_thumbnail(&cache, &new, 30);
    let original = cache.get_latest(&new).unwrap().data;
    let replacement = cache.get_latest(&old).unwrap().data;
    let source = FolderPreviewSource::capture(folder, Some(&new)).unwrap();
    assert!(write_preview(
        &cache,
        folder,
        &source,
        Default::default(),
        16
    ));
    cache
        .writer
        .lock()
        .execute_batch(
            "CREATE TRIGGER reject_cover_move BEFORE UPDATE ON folder_preview_covers
             BEGIN SELECT RAISE(ABORT, 'simulated failure'); END;",
        )
        .unwrap();
    cache.rename_cache_entry(&old, &new);
    assert_eq!(cache.get_latest(&new).unwrap().data, original);
    assert_eq!(cache.get_latest(&old).unwrap().data, replacement);
    assert!(cache.get_folder_preview_cache(folder, 16).is_some());
    assert!(!cache.has_changed_covers());
    cache
        .writer
        .lock()
        .execute_batch("DROP TRIGGER reject_cover_move")
        .unwrap();
    let pending = cache.begin_thumbnail_extraction(&old);
    cache.rename_cache_entry(&old, &new);
    assert!(!pending.is_current());
    assert!(cache.get_latest(&old).is_none());
    assert_eq!(cache.get_latest(&new).unwrap().data, replacement);
    assert!(cache.get_folder_preview_cache(folder, 16).is_none());
    assert!(cache
        .take_changed_covers()
        .contains(&(folder.to_owned(), new)));
}

#[test]
fn folder_preview_rename_wakes_a_placeholder_until_the_first_real_thumbnail() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let cover = folder.join("cover.png");
    std::fs::write(&cover, b"image").unwrap();
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let pending = cache.begin_cover_extraction(&cover, Default::default());
    assert!(cache.wait_for_cover_thumbnail(folder, &cover, &pending));
    cache.rename_cache_entry(&folder.join("replacement.png"), &cover);
    assert!(!pending.is_current());
    let affected = HashSet::from([(folder.to_owned(), cover.clone())]);
    assert_eq!(cache.take_changed_covers(), affected);
    assert!(cache.is_folder_cover(&cover));
    write_thumbnail(&cache, &cover, 200);
    assert_eq!(cache.take_changed_covers(), affected);
    assert!(!cache.is_folder_cover(&cover));
}

#[test]
fn folder_preview_rename_uncached_replacement_retires_the_previous_cover() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let cover = folder.join("cover.png");
    std::fs::write(&cover, b"image").unwrap();
    for legacy in [true, false] {
        let cache = ThumbnailDiskCache::new_in_memory().unwrap();
        let mut source = FolderPreviewSource::capture(folder, Some(&cover)).unwrap();
        if !legacy {
            source.cover_hash = Some(write_thumbnail(&cache, &cover, 10));
        }
        assert!(write_preview(
            &cache,
            folder,
            &source,
            Default::default(),
            16
        ));
        assert!(cache.get_folder_preview_cache(folder, 16).is_some());
        let pending = cache.begin_cover_extraction(&cover, Default::default());
        cache.rename_cache_entry(&folder.join("replacement.png"), &cover);
        assert!(cache.get_latest(&cover).is_none());
        assert!(cache.get_folder_preview_cache(folder, 16).is_none());
        assert!(!pending.is_current());
        assert_eq!(cache.folder_cover_version(folder, &cover), None);
        let affected = HashSet::from([(folder.to_owned(), cover.clone())]);
        assert_eq!(cache.take_changed_covers(), affected);
        write_thumbnail(&cache, &cover, 200);
        assert_eq!(cache.take_changed_covers(), affected);
    }
}
