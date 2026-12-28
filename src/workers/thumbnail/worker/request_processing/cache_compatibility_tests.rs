use super::*;

#[test]
fn watched_ts_replacement_skips_a_stale_thumbnail_even_with_identical_timestamps() {
    use crate::infrastructure::windows::file_flags::{
        clear_write_activity_for_path, mark_recent_write_activity_at, recent_write_delay,
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.TS");
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_millis(42_100);
    let text = b"export const value = 1;";
    let write_with_same_time = |bytes: &[u8]| {
        std::fs::write(&path, bytes).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let metadata = path.metadata().unwrap();
        ThumbnailSource::from_metadata(&metadata, metadata.modified().unwrap())
    };
    let mut video = [0xff; 188 * 4];
    for packet in video.as_chunks_mut::<188>().0 {
        packet[..4].copy_from_slice(&[0x47, 0x1f, 0xff, 0x10]);
    }
    let source = write_with_same_time(&video);
    cache
        .put_versioned(&path, source, 512, &[255; 16], [2, 2], None)
        .unwrap();
    let mut replacement = [b' '; 188 * 4];
    replacement[..text.len()].copy_from_slice(text);
    assert!(source == write_with_same_time(&replacement));
    assert!(cache.get_thumbnail_for_source(&path, source).is_some());
    mark_recent_write_activity_at(&path, Instant::now() - Duration::from_secs(6));
    cache.invalidate_ts_thumbnail(&path);
    assert_eq!(recent_write_delay(&path), None);
    assert!(cache.get(&path, old).is_none());
    let (tx, rx) = crossbeam_channel::unbounded();
    let (writes, pending) = crossbeam_channel::unbounded();
    process_thumbnail_request(
        &path,
        1,
        256,
        1,
        IOPriority::Interactive,
        42,
        &mut ThumbnailReply::new(&tx, None),
        &egui::Context::default(),
        &cache,
        &Semaphore::new(1),
        &dashmap::DashMap::new(),
        &mut Instant::now(),
        &writes,
        &|| false,
    );
    assert!(rx.try_recv().unwrap().data.image_data.is_empty());
    assert!(pending.is_empty());
    clear_write_activity_for_path(&path);
    crate::workers::thumbnail::clear_failure_cache(&path);
}

#[test]
fn folder_preview_reuses_file_thumbnail_from_whole_second_listing() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("image.png");
    image::RgbImage::from_pixel(32, 32, image::Rgb([30, 60, 90]))
        .save(&source)
        .unwrap();
    let modified = SystemTime::UNIX_EPOCH + Duration::from_millis(42_125);
    std::fs::File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let cache = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
    let ctx = egui::Context::default();
    let (tx, rx) = crossbeam_channel::unbounded();
    let (writes, pending) = crossbeam_channel::unbounded();
    process_thumbnail_request(
        &source,
        1,
        256,
        1,
        IOPriority::Interactive,
        42,
        &mut ThumbnailReply::new(&tx, None),
        &ctx,
        &cache,
        &Semaphore::new(1),
        &dashmap::DashMap::new(),
        &mut Instant::now(),
        &writes,
        &|| false,
    );
    assert!(!rx.try_recv().unwrap().data.image_data.is_empty());
    drop(writes);
    super::super::thumbnail_cache_writer_loop(cache.clone(), pending, ctx);
    assert!(cache
        .get_folder_cover_thumbnail(&source, modified)
        .is_some());
    assert!(cache
        .get_folder_cover_thumbnail(&source, modified + Duration::from_millis(1))
        .is_none());
}

#[test]
fn folder_preview_only_a_missing_file_invalidates_the_cover_hint() {
    use crate::workers::thumbnail::{clear_failure_cache, is_permanent_failure, mark_as_failed};

    let directory = tempfile::tempdir().unwrap();
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let failed = directory.path().join("failed.png");
    let missing = directory.path().join("missing.png");
    std::fs::write(&failed, b"incomplete").unwrap();
    mark_as_failed(failed.clone());
    let (tx, rx) = crossbeam_channel::unbounded();
    let (writes, pending) = crossbeam_channel::unbounded();
    for source in [&failed, &missing] {
        process_thumbnail_request(
            source,
            1,
            512,
            1,
            IOPriority::Interactive,
            0,
            &mut ThumbnailReply::new(&tx, None),
            &egui::Context::default(),
            &cache,
            &Semaphore::new(1),
            &dashmap::DashMap::new(),
            &mut Instant::now(),
            &writes,
            &|| false,
        );
        let result = rx.try_recv().unwrap().data;
        assert!(result.image_data.is_empty() && is_permanent_failure(source));
        assert_eq!(result.not_found, source == &missing);
        clear_failure_cache(source);
    }
    assert!(pending.is_empty());
}

#[test]
fn folder_preview_manual_retry_keeps_the_epoch_until_the_cover_is_committed() {
    use crate::infrastructure::windows::file_flags::{
        clear_write_activity_for_path, mark_recent_write_activity,
    };
    use crate::workers::thumbnail::{
        clear_transient_failure, deferred_thumbnail_snapshot, PriorityThumbnailQueue,
    };
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path();
    let cover = folder.join("image.png");
    image::RgbImage::from_pixel(16, 16, image::Rgb([10, 20, 30]))
        .save(&cover)
        .unwrap();
    let cache = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
    let waiting = cache.begin_cover_extraction(&cover, Default::default());
    assert!(cache.wait_for_cover_thumbnail(folder, &cover, &waiting));
    let ctx = egui::Context::default();
    let (tx, rx) = crossbeam_channel::unbounded();
    let (writes, pending) = crossbeam_channel::unbounded();
    let queue = PriorityThumbnailQueue::new();
    let load_id = crate::workers::thumbnail::ThumbnailLoadId::new(1).unwrap();
    queue.push_for_view(
        cover.clone(),
        1,
        512,
        IOPriority::Interactive,
        None,
        0,
        7,
        load_id,
    );
    let run = |expected_id| {
        let job = queue.claim().unwrap();
        assert_eq!(job.load_id, expected_id);
        process_thumbnail_request(
            &job.path,
            job.generation,
            job.size,
            job.request_epoch,
            job.priority,
            job.modified,
            &mut ThumbnailReply::new(&tx, job.load_id),
            &ctx,
            &cache,
            &Semaphore::new(1),
            &dashmap::DashMap::new(),
            &mut Instant::now(),
            &writes,
            &|| false,
        );
        let result = rx.try_recv().unwrap();
        assert_eq!(result.load_id, expected_id);
        assert!(rx.is_empty());
        result.data
    };
    mark_recent_write_activity(&cover);
    let blocked = run(Some(load_id));
    clear_write_activity_for_path(&cover);
    assert!(blocked.image_data.is_empty() && !blocked.not_found);
    assert!(pending.is_empty());
    let (_, retry) = deferred_thumbnail_snapshot()
        .into_iter()
        .find(|(path, _)| path == &cover)
        .unwrap();
    assert!(retry.take_if_current(&cover));
    clear_transient_failure(&cover);
    retry.requeue(&queue, cover.clone());
    let delivered = run(None);
    assert!(!delivered.image_data.is_empty());
    assert_eq!(delivered.request_epoch, 7);
    assert_eq!(delivered.requested_bucket, 512);
    drop(writes);
    super::super::thumbnail_cache_writer_loop(cache.clone(), pending, ctx);
    assert!(cache
        .take_changed_covers()
        .contains(&(folder.to_owned(), cover)));
}

#[test]
fn folder_preview_navigation_after_file_delivery_does_not_lose_the_cover_write() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path();
    let source = folder.join("cover.png");
    image::RgbImage::from_pixel(32, 32, image::Rgb([30, 60, 90]))
        .save(&source)
        .unwrap();
    let cache = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
    let cover = cache.begin_cover_extraction(&source, Default::default());
    assert!(cache.wait_for_cover_thumbnail(folder, &source, &cover));
    let ctx = egui::Context::default();
    let (tx, rx) = crossbeam_channel::unbounded();
    let (writes, pending) = crossbeam_channel::unbounded();
    process_thumbnail_request(
        &source,
        1,
        512,
        1,
        IOPriority::Interactive,
        0,
        &mut ThumbnailReply::new(&tx, None),
        &ctx,
        &cache,
        &Semaphore::new(1),
        &dashmap::DashMap::new(),
        &mut Instant::now(),
        &writes,
        // Simulate a change of panel generation exactly when the UI gets the pixels.
        &|| !rx.is_empty(),
    );
    assert!(!rx.try_recv().unwrap().data.image_data.is_empty());
    drop(writes);
    super::super::thumbnail_cache_writer_loop(cache.clone(), pending, ctx);
    assert!(cache.get_latest(&source).is_some());
    assert!(cache
        .take_changed_covers()
        .contains(&(folder.to_owned(), source)));
}

#[test]
fn folder_preview_regeneration_is_persisted_when_the_writer_queue_is_full() {
    check_cover_with_full_queue(CoverState::Stored);
}

#[test]
fn folder_preview_first_thumbnail_replaces_placeholder_when_the_writer_queue_is_full() {
    check_cover_with_full_queue(CoverState::Placeholder);
}

#[test]
fn folder_preview_first_extraction_cannot_lose_the_file_write_when_the_queue_is_full() {
    check_cover_with_full_queue(CoverState::Extracting);
}

enum CoverState {
    Stored,
    Placeholder,
    Extracting,
}

fn check_cover_with_full_queue(state: CoverState) {
    use crate::domain::folder_preview_validity::FolderPreviewValidity;
    use crate::infrastructure::disk_cache::{FolderPreviewPixels, FolderPreviewSource};

    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path();
    let source = folder.join("cover.png");
    image::RgbImage::from_pixel(32, 32, image::Rgb([180, 20, 10]))
        .save(&source)
        .unwrap();
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let modified = source.metadata().unwrap().modified().unwrap();
    let extraction = cache.begin_cover_extraction(&source, Default::default());
    if matches!(state, CoverState::Stored) {
        cache.put(&source, modified, 512, &[255; 16], 2, 2).unwrap();
        let identity = FolderPreviewSource::capture(folder, Some(&source)).unwrap();
        assert!(cache.put_folder_preview_checked(
            folder,
            16,
            FolderPreviewPixels {
                rgba: &[255; 16 * 16 * 4],
                width: 16,
                height: 16
            },
            crate::domain::folder_appearance::FolderAppearance::Original,
            &identity,
            &FolderPreviewValidity::default(),
        ));
        cache.remove_cache_for_path(&source);
    } else if matches!(state, CoverState::Placeholder) {
        assert!(cache.wait_for_cover_thumbnail(folder, &source, &extraction));
    }
    let (tx, rx) = crossbeam_channel::unbounded();
    // A zero-capacity channel without a waiting reader always rejects try_send.
    let (writes, _pending) = crossbeam_channel::bounded(0);
    process_thumbnail_request(
        &source,
        1,
        512,
        1,
        IOPriority::Interactive,
        0,
        &mut ThumbnailReply::new(&tx, None),
        &egui::Context::default(),
        &cache,
        &Semaphore::new(1),
        &dashmap::DashMap::new(),
        &mut Instant::now(),
        &writes,
        &|| false,
    );
    assert!(!rx.try_recv().unwrap().data.image_data.is_empty());
    assert!(cache
        .get_folder_cover_thumbnail(&source, modified)
        .is_some());
    assert!(!extraction.is_current());
    assert_eq!(
        cache
            .take_changed_covers()
            .contains(&(folder.to_owned(), source.clone())),
        !matches!(state, CoverState::Extracting)
    );
    assert!(cache.get_folder_preview_cache(folder, 16).is_none());
    assert_eq!(
        cache.is_folder_cover(&source),
        matches!(state, CoverState::Stored)
    );
}

#[test]
fn opaque_upload_shares_cache_pixels_but_transparency_keeps_straight_alpha_on_disk() {
    let original = Arc::new(vec![10, 20, 30, 255, 100, 80, 60, 255]);
    let mut upload = Arc::clone(&original);
    premultiply_upload(&mut upload);
    assert!(Arc::ptr_eq(&original, &upload));

    let original = Arc::new(vec![10, 20, 30, 255, 100, 80, 60, 128, 1, 2, 3, 0]);
    let mut upload = Arc::clone(&original);
    premultiply_upload(&mut upload);
    assert_eq!(&upload[..], &[10, 20, 30, 255, 50, 40, 30, 128, 0, 0, 0, 0]);
    assert_eq!(&original[4..], &[100, 80, 60, 128, 1, 2, 3, 0]);
}

#[test]
fn existing_video_cache_hit_skips_source_io_and_both_extractors() {
    let directory = tempfile::tempdir().unwrap();
    let cache_dir = directory.path().join("cache");
    let source = directory.path().join("clip.mkv"); // Deliberately nonexistent.
    let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(42);
    {
        let cache = ThumbnailDiskCache::new(cache_dir.clone()).unwrap();
        cache.put(&source, modified, 512, &[255; 16], 2, 2).unwrap();
    }
    let cache = ThumbnailDiskCache::new(cache_dir).unwrap();
    let (tx, rx) = crossbeam_channel::unbounded();
    let (cache_write_tx, cache_write_rx) = crossbeam_channel::unbounded();
    process_thumbnail_request(
        &source,
        1,
        256,
        1,
        IOPriority::Interactive,
        42,
        &mut ThumbnailReply::new(&tx, None),
        &egui::Context::default(),
        &cache,
        &Semaphore::new(1),
        &dashmap::DashMap::new(),
        &mut Instant::now(),
        &cache_write_tx,
        &|| panic!("Cache hit must never enter extraction"),
    );
    let result = rx.try_recv().unwrap().data;
    assert!(!result.not_found);
    assert_eq!((result.width, result.height), (2, 2));
    assert_eq!(result.requested_bucket, 256);
    assert!(!result.image_data.is_empty());
    assert!(
        cache_write_rx.is_empty(),
        "An existing entry must not be regenerated"
    );
    assert!(!source.exists());
}
