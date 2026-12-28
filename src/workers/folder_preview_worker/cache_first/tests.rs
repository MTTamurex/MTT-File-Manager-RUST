use super::*;
use crate::domain::folder_appearance::FolderAppearance;
use crate::domain::folder_preview_validity::FolderPreviewRequests;
use crate::workers::folder_preview_worker::CachedFolderPreview;
use std::path::PathBuf;
use std::time::Duration;

fn cache_at(dir: &tempfile::TempDir) -> Arc<ThumbnailDiskCache> {
    Arc::new(ThumbnailDiskCache::new(dir.path().join("cache")).unwrap())
}

fn put_snapshot(cache: &ThumbnailDiskCache, path: &std::path::Path) {
    // Source deliberately does not exist. Only SQLite may be used to display it.
    cache.put_folder_preview_cache(path, 128, &[40, 80, 120, 128].repeat(128 * 128), 128, 128);
}

#[test]
fn folder_preview_cache_first_displays_db_artwork_without_source_access() {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_at(&dir);
    let path = dir.path().join("unavailable-folder");
    put_snapshot(&cache, &path);
    let mut request = FolderPreviewRequest::new(path, 64, None);
    let result = cached_result(&mut request, FolderAppearance::Original, &cache).unwrap();
    let image = result.image.as_ref().unwrap();
    assert_eq!(image.size, [128, 128]);
    assert_eq!(image.as_raw().len(), 128 * 128 * 4);
    assert!(result.validation_pending);
    assert!(!result.replaces_texture());
    assert_eq!(request.mode, FolderPreviewRequestMode::ValidateCached);
}

#[test]
fn folder_preview_cache_first_rejects_artwork_for_a_different_cover() {
    use crate::infrastructure::disk_cache::FolderPreviewPixels;
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_at(&dir);
    let folder = dir.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let old = folder.join("first.jpg");
    let new = folder.join("second.jpg");
    std::fs::write(&old, b"image").unwrap();
    let source = FolderPreviewSource::capture(&folder, Some(&old)).unwrap();
    assert!(cache.put_folder_preview_checked(
        &folder,
        128,
        FolderPreviewPixels {
            rgba: &[255; 128 * 128 * 4],
            width: 128,
            height: 128,
        },
        FolderAppearance::Original,
        &source,
        &Default::default(),
    ));
    let mut request = FolderPreviewRequest::new(folder.clone(), 128, Some(new));
    assert!(cached_result(&mut request, FolderAppearance::Original, &cache).is_none());
    assert_eq!(request.mode, FolderPreviewRequestMode::Load);
    // A matching hint still works without accessing the original drive.
    std::fs::rename(&old, folder.join("moved.jpg")).unwrap();
    let mut request = FolderPreviewRequest::new(folder, 128, Some(old));
    assert!(cached_result(&mut request, FolderAppearance::Original, &cache).is_some());
}

#[test]
fn folder_preview_unhinted_snapshot_retains_the_stored_cover_during_validation() {
    use crate::infrastructure::disk_cache::FolderPreviewPixels;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let cover = folder.join("image.png");
    std::fs::write(&cover, b"image").unwrap();
    let mut source = FolderPreviewSource::capture(&folder, Some(&cover)).unwrap();
    let modified = cover.metadata().unwrap().modified().unwrap();
    {
        let cache = cache_at(&dir);
        source.cover_hash = cache
            .put_versioned(&cover, modified, 512, &[255; 16], [2, 2], None)
            .unwrap();
        assert!(cache.put_folder_preview_checked(
            &folder,
            128,
            FolderPreviewPixels {
                rgba: &[255; 128 * 128 * 4],
                width: 128,
                height: 128,
            },
            FolderAppearance::Original,
            &source,
            &Default::default(),
        ));
    }
    let cache = cache_at(&dir);
    let mut request = FolderPreviewRequest::new(folder.clone(), 128, None);
    let result = cached_result(&mut request, FolderAppearance::Original, &cache).unwrap();
    assert_eq!(result.cache_source, Some(source));
    assert_eq!(result.cover_path.as_ref(), Some(&cover));
    // The source worker still discovers the current cover independently.
    assert!(request.cover_path.is_none());
    cache.remove_folder_preview_cache(&folder);
    cache.put(&cover, modified, 512, &[0; 16], 2, 2).unwrap();
    assert!(cache.take_changed_covers().contains(&(folder, cover)));
}

#[test]
fn folder_preview_cache_first_preserves_ram_source_for_background_validation() {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_at(&dir);
    let path = dir.path().join("folder");
    std::fs::create_dir(&path).unwrap();
    let source = FolderPreviewSource::capture(&path, None).unwrap();
    let image = Arc::new(egui::ColorImage::filled([128, 128], egui::Color32::WHITE));
    let cached = CachedFolderPreview {
        image: image.clone(),
        appearance: FolderAppearance::Original.into(),
        source: source.clone(),
    };
    std::fs::rename(&path, dir.path().join("renamed-folder")).unwrap();
    let mut request = FolderPreviewRequest::new(path, 64, None).with_cached_preview(Some(cached));
    let result = cached_result(&mut request, FolderAppearance::Original, &cache).unwrap();
    assert!(Arc::ptr_eq(result.image.as_ref().unwrap(), &image));
    assert_eq!(request.validation_source, Some(source));
    assert!(
        request.cached_preview.is_none(),
        "validation queue must not retain pixel buffers"
    );
}

#[test]
fn folder_preview_cache_first_bypasses_known_invalidations_and_cancelled_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_at(&dir);
    let path = dir.path().join("unavailable-folder");
    put_snapshot(&cache, &path);
    let mut refresh = FolderPreviewRequest::new(path.clone(), 64, None).require_validation(true);
    assert!(cached_result(&mut refresh, FolderAppearance::Original, &cache).is_none());
    let mut requests = FolderPreviewRequests::default();
    let validity = requests.begin(&path);
    requests.invalidate(&path);
    let mut cancelled = FolderPreviewRequest::new(path, 64, None).with_validity(validity);
    assert!(cached_result(&mut cancelled, FolderAppearance::Original, &cache).is_none());
}

#[test]
fn folder_preview_cache_first_continues_when_validation_queue_is_full() {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_at(&dir);
    let (requests_tx, requests_rx) = crossbeam_channel::bounded(4);
    let (slow_tx, slow_rx) = crossbeam_channel::bounded(1);
    let (results_tx, results_rx) = std::sync::mpsc::channel();
    // Simulate an indefinitely stalled Cryptomator validator. No source worker
    // consumes this queue, yet both cached images must still reach the UI.
    slow_tx
        .send(FolderPreviewRequest::new(
            PathBuf::from("busy-folder"),
            64,
            None,
        ))
        .unwrap();
    spawn_folder_preview_cache_worker(
        requests_rx,
        slow_tx,
        results_tx,
        egui::Context::default(),
        cache.clone(),
    );
    for index in 0..2 {
        let path = dir.path().join(format!("unavailable-folder-{index}"));
        put_snapshot(&cache, &path);
        requests_tx
            .send(FolderPreviewRequest::new(path, 64, None))
            .unwrap();
    }
    for _ in 0..2 {
        let image = results_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(image.validation_pending && image.image.is_some());
        let completion = results_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!completion.validation_pending && completion.retry_after_source_change);
    }
    requests_tx
        .send(
            FolderPreviewRequest::new(PathBuf::from("changed-folder"), 128, None)
                .require_validation(true),
        )
        .unwrap();
    let refresh = results_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(refresh.retry_after_source_change && !refresh.is_background_validation());
    assert_eq!(slow_rx.len(), 1);
    drop(requests_tx);
    assert!(matches!(
        results_rx.recv_timeout(Duration::from_secs(5)),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    ));
}

#[test]
fn folder_preview_cache_first_miss_goes_to_source_queue() {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_at(&dir);
    let (requests_tx, requests_rx) = crossbeam_channel::bounded(1);
    let (slow_tx, slow_rx) = crossbeam_channel::bounded(1);
    let (results_tx, results_rx) = std::sync::mpsc::channel();
    spawn_folder_preview_cache_worker(
        requests_rx,
        slow_tx,
        results_tx,
        egui::Context::default(),
        cache,
    );
    let path = dir.path().join("folder");
    requests_tx
        .send(FolderPreviewRequest::new(path.clone(), 64, None))
        .unwrap();
    let request = slow_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(request.path, path);
    assert_eq!(request.mode, FolderPreviewRequestMode::Load);
    assert!(results_rx.try_recv().is_err());
    drop(requests_tx);
    assert!(matches!(
        results_rx.recv_timeout(Duration::from_secs(5)),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    ));
}

#[test]
fn folder_preview_unreadable_directory_does_not_replace_cached_artwork_with_empty_pixels() {
    use crate::infrastructure::folder_compose::FolderComposer;
    use crate::workers::folder_preview_worker::{
        spawn_folder_preview_worker, FolderPreviewTraceCounters,
    };
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

    let dir = tempfile::tempdir().unwrap();
    let cache = cache_at(&dir);
    let folder = dir.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    put_snapshot(&cache, &folder);
    let mut request = FolderPreviewRequest::new(folder.clone(), 128, None);
    let cached = cached_result(&mut request, FolderAppearance::Original, &cache).unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(&folder)
        .unwrap();
    let (tx, rx) = crossbeam_channel::bounded(1);
    let (results, received) = std::sync::mpsc::channel();
    let trace = Arc::new(FolderPreviewTraceCounters::default());
    spawn_folder_preview_worker(
        rx,
        results,
        egui::Context::default(),
        cache.clone(),
        Arc::new(FolderComposer::try_new().unwrap()),
        trace.clone(),
    );
    tx.send(request).unwrap();
    let validation = received.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(validation.placeholder && validation.retry_after_source_change);
    assert!(validation.image.is_none());
    assert!(validation.cache_source.is_none());
    assert_eq!(trace.take_snapshot().composes, 0);
    drop(lock);
    let mut request = FolderPreviewRequest::new(folder, 128, None);
    let restored = cached_result(&mut request, FolderAppearance::Original, &cache).unwrap();
    assert_eq!(restored.image, cached.image);
    drop(tx);
    assert!(matches!(
        received.recv_timeout(Duration::from_secs(5)),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    ));
}

#[test]
fn folder_preview_cache_first_unchanged_source_needs_no_second_upload() {
    validate_snapshot(false);
}

#[test]
fn folder_preview_cache_first_changed_source_replaces_same_resolution() {
    validate_snapshot(true);
}

fn validate_snapshot(change_source: bool) {
    use crate::infrastructure::disk_cache::FolderPreviewPixels;
    use crate::infrastructure::folder_compose::FolderComposer;
    use crate::workers::folder_preview_worker::{
        spawn_folder_preview_worker, FolderPreviewTraceCounters,
    };
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_at(&dir);
    let path = dir.path().join("folder");
    std::fs::create_dir(&path).unwrap();
    let cover = path.join("cover.jpg");
    std::fs::write(&cover, b"image").unwrap();
    let source = FolderPreviewSource::capture(&path, Some(&cover)).unwrap();
    let mut request = FolderPreviewRequest::new(path.clone(), 128, Some(cover.clone()));
    let old_pixels = [30, 60, 90, 255].repeat(128 * 128);
    cache.put_folder_preview_checked(
        &path,
        128,
        FolderPreviewPixels {
            rgba: &old_pixels,
            width: 128,
            height: 128,
        },
        FolderAppearance::Original,
        &source,
        &request.validity,
    );
    let first = cached_result(&mut request, FolderAppearance::Original, &cache).unwrap();
    if change_source {
        std::fs::write(&cover, b"changed image").unwrap();
        let updated = FolderPreviewSource::capture(&path, Some(&cover)).unwrap();
        assert_ne!(source, updated);
        // Another producer has already persisted fresh artwork. The validator
        // must replace the speculative image, not discard it for having equal size.
        let new_pixels = [200, 150, 100, 255].repeat(128 * 128);
        cache.put_folder_preview_checked(
            &path,
            128,
            FolderPreviewPixels {
                rgba: &new_pixels,
                width: 128,
                height: 128,
            },
            FolderAppearance::Original,
            &updated,
            &request.validity,
        );
    }
    let (source_tx, source_rx) = crossbeam_channel::bounded(1);
    let (results_tx, results_rx) = std::sync::mpsc::channel();
    let trace = Arc::new(FolderPreviewTraceCounters::default());
    spawn_folder_preview_worker(
        source_rx,
        results_tx,
        egui::Context::default(),
        cache,
        Arc::new(FolderComposer::try_new().unwrap()),
        trace.clone(),
    );
    source_tx.send(request).unwrap();
    let validated = results_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(!validated.validation_pending && validated.is_background_validation());
    assert!(!validated.retry_after_source_change);
    if change_source {
        assert_eq!(
            validated.image.as_ref().unwrap().size,
            first.image.as_ref().unwrap().size
        );
        assert_ne!(validated.image, first.image);
        assert!(!validated.should_keep_texture([128, 128]));
    } else {
        assert!(validated.image.is_none());
    }
    assert_eq!(trace.take_snapshot().composes, 0);
    drop(source_tx);
    assert!(matches!(
        results_rx.recv_timeout(Duration::from_secs(5)),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    ));
}
