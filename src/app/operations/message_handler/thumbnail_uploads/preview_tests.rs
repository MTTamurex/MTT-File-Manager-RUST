use super::folder_budget::Frame;
use crate::app::init_workers::spawn_folder_preview_workers;
use crate::infrastructure::disk_cache::ThumbnailDiskCache;
use crate::infrastructure::folder_compose::FolderComposer;
use crate::workers::folder_preview_worker::{FolderPreviewRequest, FolderPreviewTraceCounters};
use eframe::egui;
use std::sync::Arc;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(20);

#[test]
fn folder_preview_style_switch_reuses_the_cover_but_never_the_other_styles_pixels() {
    use crate::domain::folder_appearance::{FolderPreviewStyle, FolderPreviewVariant};
    let dir = tempfile::tempdir().unwrap();
    let cover = dir.path().join("image.png");
    image::RgbImage::from_pixel(64, 64, image::Rgb([10, 40, 240]))
        .save(&cover)
        .unwrap();
    let ctx = egui::Context::default();
    let trace = Arc::new(FolderPreviewTraceCounters::default());
    let (requests, results) = spawn_folder_preview_workers(
        &ctx,
        Arc::new(ThumbnailDiskCache::new_in_memory().unwrap()),
        Some(Arc::new(FolderComposer::try_new().unwrap())),
        trace.clone(),
    );
    let request = FolderPreviewRequest::new(dir.path().to_owned(), 128, Some(cover));
    let load = |style, previous| {
        let variant = FolderPreviewVariant {
            style,
            ..Default::default()
        };
        crate::ui::folder_appearance::remember(&ctx, variant);
        requests
            .send(request.clone().with_cached_preview(previous))
            .unwrap();
        let result = results.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(result.appearance, variant);
        result.cached_preview().unwrap()
    };
    let classic = load(FolderPreviewStyle::Classic, None);
    let open = load(FolderPreviewStyle::Open, Some(classic.clone()));
    assert_eq!(classic.source, open.source);
    assert_ne!(classic.image, open.image);
    assert_eq!(trace.take_snapshot().composes, 2);
    let restored = load(FolderPreviewStyle::Classic, Some(open));
    assert_eq!(restored.source, classic.source);
    assert!(results
        .recv_timeout(TIMEOUT)
        .unwrap()
        .is_background_validation());
    assert_eq!(trace.take_snapshot().composes, 0);
}

#[test]
fn folder_preview_first_thumbnail_wakes_a_cover_with_missing_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().to_owned();
    let cover = folder.join("image.png");
    let cache = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
    let (requests, results) = spawn_folder_preview_workers(
        &egui::Context::default(),
        cache.clone(),
        Some(Arc::new(FolderComposer::try_new().unwrap())),
        Arc::new(FolderPreviewTraceCounters::default()),
    );
    let request = FolderPreviewRequest::new(folder.clone(), 128, Some(cover.clone()));
    requests.send(request.clone()).unwrap();
    let missing = results.recv_timeout(TIMEOUT).unwrap();
    assert!(missing.placeholder && missing.image.is_none());

    // The thumbnail can become available after the last automatic retry.
    std::fs::write(&cover, b"image").unwrap();
    let modified = cover.metadata().unwrap().modified().unwrap();
    cache.put(&cover, modified, 512, &[255; 16], 2, 2).unwrap();
    assert!(cache.take_changed_covers().contains(&(folder, cover)));
    requests.send(request.require_validation(true)).unwrap();
    let recovered = results.recv_timeout(TIMEOUT).unwrap();
    assert!(recovered.cached_preview().is_some());
}

#[test]
fn folder_preview_replaced_image_with_preserved_timestamp_uses_new_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().to_owned();
    let cover = folder.join("image.png");
    let modified = std::time::UNIX_EPOCH + Duration::from_secs(400);
    let save = |width, color| {
        image::RgbImage::from_pixel(width, 32, image::Rgb(color))
            .save(&cover)
            .unwrap();
        let file = std::fs::File::options().write(true).open(&cover).unwrap();
        file.set_modified(modified).unwrap();
        file.metadata().unwrap().len()
    };
    let cache = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
    let (requests, results) = spawn_folder_preview_workers(
        &egui::Context::default(),
        cache.clone(),
        Some(Arc::new(FolderComposer::try_new().unwrap())),
        Arc::new(FolderPreviewTraceCounters::default()),
    );
    let request = FolderPreviewRequest::new(folder, 128, Some(cover.clone()));
    let old_len = save(32, [255, 0, 0]);
    requests.send(request.clone()).unwrap();
    let old = results.recv_timeout(TIMEOUT).unwrap();
    let previous = old.cached_preview().unwrap();
    let old_hash = previous.source.cover_hash.unwrap();
    assert_ne!(save(192, [0, 0, 255]), old_len);
    assert!(!previous.source.is_current());
    requests
        .send(request.with_cached_preview(Some(previous)))
        .unwrap();
    assert!(results.recv_timeout(TIMEOUT).unwrap().validation_pending);
    let updated = results.recv_timeout(TIMEOUT).unwrap();
    assert!(updated.is_background_validation());
    assert_ne!(updated.cache_source.unwrap().cover_hash.unwrap(), old_hash);
    assert_eq!(cache.get_latest(&cover).unwrap().width, 192);
}

#[test]
fn folder_preview_recovers_from_recent_writes_without_a_file_thumbnail_request() {
    use crate::infrastructure::windows::file_flags::{
        clear_write_activity_for_path, mark_recent_write_activity,
    };
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().to_owned();
    let cover = folder.join("cover.png");
    image::RgbImage::from_pixel(32, 32, image::Rgb([60, 90, 180]))
        .save(&cover)
        .unwrap();
    let cache = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
    let (requests, results) = spawn_folder_preview_workers(
        &egui::Context::default(),
        cache.clone(),
        Some(Arc::new(FolderComposer::try_new().unwrap())),
        Arc::new(FolderPreviewTraceCounters::default()),
    );
    let request = FolderPreviewRequest::new(folder.clone(), 512, Some(cover.clone()));
    mark_recent_write_activity(&cover);
    requests.send(request.clone()).unwrap();
    let blocked = results.recv_timeout(TIMEOUT).unwrap();
    clear_write_activity_for_path(&cover);
    assert!(blocked.retry_after_source_change && blocked.cached_preview().is_none());
    assert!(cache.get_latest(&cover).is_none());
    requests.send(request.require_validation(true)).unwrap();
    let ready = results.recv_timeout(TIMEOUT).unwrap();
    assert!(!ready.retry_after_source_change && ready.replaces_texture());
    assert_eq!(ready.cached_preview().unwrap().image.width(), 512);
    assert_ne!(ready.image, blocked.image);
    assert!(cache.get_latest(&cover).is_some());
    assert!(cache.get_folder_preview_cache(&folder, 512).is_some());
    // The UI consumes changes before accepting this result. Reporting our
    // own write would cancel the successful refresh and start another one.
    assert!(cache.take_changed_covers().is_empty());
}

#[test]
fn folder_preview_temporary_placeholder_is_replaced_by_the_first_thumbnail() {
    use crate::infrastructure::windows::file_flags::{
        clear_write_activity_for_path, mark_recent_write_activity,
    };
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let cover = folder.join("image.png");
    std::fs::write(&cover, b"incomplete").unwrap();
    let cache = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
    let (requests, results) = spawn_folder_preview_workers(
        &egui::Context::default(),
        cache.clone(),
        Some(Arc::new(FolderComposer::try_new().unwrap())),
        Arc::new(FolderPreviewTraceCounters::default()),
    );
    let request = FolderPreviewRequest::new(folder.clone(), 128, Some(cover.clone()));
    mark_recent_write_activity(&cover);
    requests.send(request.clone()).unwrap();
    let placeholder = results.recv_timeout(TIMEOUT).unwrap();
    clear_write_activity_for_path(&cover);
    assert!(placeholder.image.is_some() && placeholder.cached_preview().is_none());
    assert!(placeholder.retry_after_source_change);
    assert!(placeholder.should_keep_texture([64, 43]));
    assert!(cache.get_folder_preview_cache(&folder, 128).is_none());
    assert!(cache.is_folder_cover(&cover));
    assert!(!cache.has_changed_covers());

    let modified = cover.metadata().unwrap().modified().unwrap();
    cache
        .put(&cover, modified, 512, &[255; 16 * 16 * 4], 16, 16)
        .unwrap();
    assert!(cache
        .take_changed_covers()
        .contains(&(folder.clone(), cover)));
    requests.send(request.require_validation(true)).unwrap();
    let ready = results.recv_timeout(TIMEOUT).unwrap();
    assert!(ready.cached_preview().is_some());
    assert_ne!(ready.image, placeholder.image);
    // A soft reload can clear the UI's in-flight markers before this arrives.
    assert!(ready.replaces_texture() && !ready.is_background_validation());
    assert!(!ready.should_keep_texture(placeholder.image.unwrap().size));
    assert!(!cache.has_changed_covers());
    drop(requests);
    assert!(matches!(
        results.recv_timeout(TIMEOUT),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    ));
}

#[test]
fn folder_preview_worker_replaces_ram_snapshot_after_only_the_thumbnail_changes() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let cover = folder.join("clip.mp4");
    // No decodable video: recomposition must reuse the exact stored image.
    std::fs::write(&cover, b"video").unwrap();
    let modified = cover.metadata().unwrap().modified().unwrap();
    let cache = Arc::new(ThumbnailDiskCache::new(dir.path().join("cache")).unwrap());
    let trace = Arc::new(FolderPreviewTraceCounters::default());
    let (requests, results) = spawn_folder_preview_workers(
        &egui::Context::default(),
        cache.clone(),
        Some(Arc::new(FolderComposer::try_new().unwrap())),
        trace.clone(),
    );
    let request = FolderPreviewRequest::new(folder.clone(), 128, Some(cover.clone()));
    cache
        .put(
            &cover,
            modified,
            512,
            &[250, 5, 5, 255].repeat(64 * 64),
            64,
            64,
        )
        .unwrap();
    requests.send(request.clone()).unwrap();
    let original = results.recv_timeout(TIMEOUT).unwrap();
    let ram = original.cached_preview().unwrap();
    assert_eq!(trace.take_snapshot().composes, 1);
    cache.remove_cache_for_path(&cover);
    cache
        .put(
            &cover,
            modified,
            512,
            &[5, 5, 250, 255].repeat(64 * 64),
            64,
            64,
        )
        .unwrap();
    assert!(cache
        .take_changed_covers()
        .contains(&(folder.clone(), cover.clone())));
    requests
        .send(request.clone().with_cached_preview(Some(ram)))
        .unwrap();
    let speculative = results.recv_timeout(TIMEOUT).unwrap();
    assert!(speculative.validation_pending);
    assert!(Arc::ptr_eq(
        speculative.image.as_ref().unwrap(),
        original.image.as_ref().unwrap(),
    ));
    let corrected = results.recv_timeout(TIMEOUT).unwrap();
    assert!(corrected.is_background_validation() && !corrected.validation_pending);
    assert!(!corrected.retry_after_source_change);
    assert_ne!(corrected.image, original.image);
    assert_ne!(corrected.cache_source, original.cache_source);
    assert!(corrected.cached_preview().is_some());
    assert_eq!(trace.take_snapshot().composes, 1);

    requests.send(request.clone()).unwrap();
    let hit = results.recv_timeout(TIMEOUT).unwrap();
    assert!(hit.validation_pending);
    assert_eq!(hit.cache_source, corrected.cache_source);
    let confirmed = results.recv_timeout(TIMEOUT).unwrap();
    assert!(confirmed.image.is_none() && !confirmed.retry_after_source_change);
    assert_eq!(trace.take_snapshot().composes, 0);
    assert!(!cache.has_changed_covers());

    std::fs::rename(&cover, folder.join("moved.mp4")).unwrap();
    requests.send(request.require_validation(true)).unwrap();
    let missing = results.recv_timeout(TIMEOUT).unwrap();
    assert!(missing.placeholder && missing.retry_after_source_change && missing.image.is_none());
    assert_eq!(trace.take_snapshot().composes, 0);
    drop(requests);
    assert!(matches!(
        results.recv_timeout(TIMEOUT),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    ));
}

#[test]
#[ignore = "synthetic 512px timing with real workers and headless egui texture submissions"]
fn folder_preview_pipeline_timing() {
    const COUNT: usize = 48;
    let dir = tempfile::tempdir().unwrap();
    let cache = Arc::new(ThumbnailDiskCache::new(dir.path().join("cache")).unwrap());
    let trace = Arc::new(FolderPreviewTraceCounters::default());
    let ctx = egui::Context::default();
    let (requests, results) = spawn_folder_preview_workers(
        &ctx,
        cache,
        Some(Arc::new(FolderComposer::try_new().unwrap())),
        trace.clone(),
    );
    let mut batch = Vec::new();
    for index in 0..COUNT {
        let folder = dir.path().join(format!("folder-{index}"));
        std::fs::create_dir(&folder).unwrap();
        let cover = folder.join("image.png");
        image::RgbImage::from_fn(512, 512, |x, y| {
            image::Rgb([x as u8, y as u8, (x ^ y) as u8 ^ index as u8])
        })
        .save(&cover)
        .unwrap();
        batch.push(FolderPreviewRequest::new(folder, 512, Some(cover)));
    }
    for pass in ["cold", "disk", "ram"] {
        let start = Instant::now();
        for request in &batch {
            requests.send(request.clone()).unwrap();
        }
        let mut ready = Vec::new();
        let mut completions = 0;
        while completions < COUNT {
            let result = results.recv_timeout(TIMEOUT).unwrap();
            assert!(!result.retry_after_source_change);
            completions += usize::from(!result.validation_pending);
            ready.push(result);
        }
        let workers = start.elapsed();
        assert_eq!(
            trace.take_snapshot().composes,
            if pass == "cold" { COUNT as u64 } else { 0 }
        );
        let mut ready = ready.into_iter();
        let mut textures = Vec::new();
        let mut frames = 0;
        let mut next = Vec::new();
        let start = Instant::now();
        while ready.len() > 0 {
            let frame = Frame {
                conservative: true,
                scrolling: false,
                playing: false,
                burst: false,
                critical: false,
                file_backlog: false,
                spare_uploads: 12,
                spare_time: Duration::from_millis(6),
            };
            let (uploaded, _) = frame.drain(|| {
                let data = ready.next()?;
                let Some(image) = &data.image else {
                    return Some(false);
                };
                assert_eq!(image.width(), 512);
                textures.push(ctx.load_texture(
                    "preview",
                    image.clone(),
                    egui::TextureOptions::LINEAR,
                ));
                let ram = (pass == "disk").then(|| data.cached_preview().unwrap());
                next.push(
                    FolderPreviewRequest::new(data.path, 512, data.cover_path)
                        .with_cached_preview(ram),
                );
                Some(true)
            });
            frames += usize::from(uploaded);
        }
        assert_eq!(textures.len(), COUNT);
        eprintln!("pass={pass} items={COUNT} workers_and_validation={workers:?} ready_uploads={:?} upload_frames={frames}", start.elapsed());
        batch = next;
    }
    drop(requests);
    assert!(matches!(
        results.recv_timeout(TIMEOUT),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    ));
}
