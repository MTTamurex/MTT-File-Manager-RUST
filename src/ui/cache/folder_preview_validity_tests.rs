use super::*;

#[test]
fn folder_preview_failed_upgrade_does_not_retry_on_every_frame() {
    let mut cache = CacheManager::new();
    let path = PathBuf::from("folder");
    cache.note_folder_preview_request_sent(&path, 256);
    assert!(!cache.should_throttle_folder_preview_request(&path, 512));
    cache.note_folder_preview_request_sent(&path, 512);
    assert!(matches!(
        cache.folder_preview_wait(&path, 512),
        Some(FolderPreviewWait::Cooldown(_))
    ));
    assert!(cache.should_throttle_folder_preview_request(&path, 512));
    assert!(cache.should_throttle_folder_preview_request(&path, 256));
    cache.invalidate_folder_preview(&path);
    assert!(!cache.should_throttle_folder_preview_request(&path, 512));
}

#[test]
fn folder_preview_unavailable_cover_waits_for_retry_or_change_after_scrolling() {
    let mut cache = CacheManager::new();
    let path = PathBuf::from("folder");
    let ctx = egui::Context::default();
    let texture = ctx.load_texture(
        "preview",
        egui::ColorImage::filled([128, 96], egui::Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    cache.put_folder_preview(path.clone(), texture);
    cache.mark_folder_preview_unavailable(&path);
    assert_eq!(
        cache.folder_preview_wait(&path, 512),
        Some(FolderPreviewWait::Source)
    );
    cache.forget_folder_preview_request_cooldown(&path);
    assert!(cache.should_throttle_folder_preview_request(&path, 512));
    cache.invalidate_folder_preview_preserving_texture(&path);
    assert!(cache.has_folder_preview(&path));
    assert!(!cache.should_throttle_folder_preview_request(&path, 512));
    cache.mark_folder_preview_unavailable(&path);
    cache.cancel_folder_preview_jobs();
    assert!(!cache.has_folder_preview(&path));
    assert!(!cache.should_throttle_folder_preview_request(&path, 512));
    assert!(cache.folder_preview_requires_validation(&path));
}

#[test]
fn folder_preview_missing_metadata_retries_only_after_resolution_and_stops_after_three() {
    let mut cache = CacheManager::new();
    let folder = PathBuf::from("folder");
    for retained in [false, true] {
        if retained {
            let texture = egui::Context::default().load_texture(
                "preview",
                egui::ColorImage::filled([16, 16], egui::Color32::WHITE),
                egui::TextureOptions::LINEAR,
            );
            cache.put_folder_preview(folder.clone(), texture);
        }
        for retry in [true, true, true, false] {
            cache.note_folder_preview_request_sent(&folder, 512);
            assert_eq!(cache.retry_missing_folder_preview_source(&folder), retry);
            cache.forget_folder_preview_request_cooldown(&folder);
            assert!(cache.should_throttle_folder_preview_request(&folder, 512));
            assert_eq!(cache.has_folder_preview(&folder), retained);
            if retry {
                cache.resume_folder_preview_source(&folder);
                assert!(!cache.should_throttle_folder_preview_request(&folder, 512));
                assert!(cache.folder_preview_requires_validation(&folder));
                if retained {
                    let texture = cache.folder_preview_cache.peek(&folder).unwrap();
                    assert!(texture.needs_recheck());
                }
            }
        }
        cache.cancel_folder_preview_jobs_except(&[folder.clone()].into_iter().collect());
        assert!(cache.waiting_for_folder_preview_source(&folder));
        cache.cancel_folder_preview_jobs();
        assert!(!cache.should_throttle_folder_preview_request(&folder, 512));
        assert!(cache.retry_missing_folder_preview_source(&folder));
        cache.invalidate_folder_preview(&folder);
        assert!(!cache.waiting_for_folder_preview_source(&folder));
    }
}

#[test]
fn folder_preview_cancelled_refresh_cannot_block_loading_on_return() {
    let ctx = egui::Context::default();
    let stale = PathBuf::from("folder-a");
    let valid = PathBuf::from("folder-b");
    for timed_out in [false, true] {
        let mut cache = CacheManager::new();
        for path in [&stale, &valid] {
            let texture = ctx.load_texture(
                "preview",
                egui::ColorImage::filled([16, 16], egui::Color32::WHITE),
                egui::TextureOptions::LINEAR,
            );
            cache.put_folder_preview(path.clone(), texture);
        }
        cache.invalidate_folder_preview_preserving_texture(&stale);
        let job = cache.folder_preview_requests.begin(&stale);
        assert!(cache.start_folder_preview_loading(stale.clone()));
        assert!(cache.has_folder_preview(&stale));
        if timed_out {
            cache.folder_preview_loading_started.put(
                stale.clone(),
                Instant::now() - FOLDER_PREVIEW_LOADING_STALE_AFTER,
            );
            assert_eq!(cache.prune_stale_folder_preview_loading(), 1);
        } else {
            cache.cancel_folder_preview_jobs();
        }
        assert!(!job.is_current());
        assert!(!cache.has_folder_preview(&stale));
        assert!(cache.has_folder_preview(&valid));
        assert!(cache.folder_preview_requires_validation(&stale));
        assert!(cache.start_folder_preview_loading(stale.clone()));
    }
}

#[test]
fn folder_preview_dual_panel_navigation_keeps_only_the_other_panels_jobs() {
    let ctx = egui::Context::default();
    let mut cache = CacheManager::new();
    let leaving = PathBuf::from("leaving");
    let staying = PathBuf::from("staying");
    let pending = PathBuf::from("pending");
    let confirmed = PathBuf::from("confirmed");
    for path in [&leaving, &staying, &pending, &confirmed] {
        let texture = ctx.load_texture(
            "preview",
            egui::ColorImage::filled([16, 16], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        cache.put_folder_preview(path.clone(), texture);
        cache.note_folder_preview_request_sent(path, 512);
    }
    for path in [&leaving, &staying] {
        cache.require_folder_preview_validation(path);
        assert!(cache.start_folder_preview_loading(path.clone()));
    }
    cache.mark_folder_preview_pending(&pending);
    cache.mark_folder_preview_pending(&confirmed);
    cache.mark_folder_preview_validated(&confirmed);
    let old = cache.folder_preview_requests.begin(&leaving);
    let other = cache.folder_preview_requests.begin(&staying);
    let check = cache.folder_preview_requests.begin(&pending);
    cache.cancel_folder_preview_jobs_except(&[staying.clone()].into_iter().collect());

    assert!(other.is_current() && cache.has_folder_preview(&staying));
    assert!(cache.is_folder_preview_loading(&staying));
    assert!(cache.folder_preview_loading_started.contains(&staying));
    assert!(cache.should_throttle_folder_preview_request(&staying, 512));
    assert!(!old.is_current() && !check.is_current());
    for path in [&leaving, &pending] {
        assert!(!cache.is_folder_preview_loading(path));
        assert!(!cache.folder_preview_loading_started.contains(path));
        assert!(!cache.should_throttle_folder_preview_request(path, 512));
        assert!(!cache.has_folder_preview(path));
    }
    assert!(cache.folder_preview_requires_validation(&leaving));
    assert!(!cache.folder_preview_requires_validation(&pending));
    assert!(cache.has_folder_preview(&confirmed));
    assert!(cache.folder_preview_requests.begin(&leaving).is_current());
}

#[test]
fn folder_preview_rename_cancels_both_paths_and_only_moves_the_source_texture() {
    let ctx = egui::Context::default();
    let old = PathBuf::from("before");
    let new = PathBuf::from("after");
    for has_source in [true, false] {
        let mut cache = CacheManager::new();
        let texture = |name| {
            ctx.load_texture(
                name,
                egui::ColorImage::filled([16, 16], egui::Color32::WHITE),
                egui::TextureOptions::LINEAR,
            )
        };
        let source = texture("source");
        if has_source {
            cache.put_folder_preview(old.clone(), source.clone());
        }
        cache.put_folder_preview(new.clone(), texture("destination"));
        for path in [&old, &new] {
            cache.start_folder_preview_loading(path.clone());
            cache.note_folder_preview_request_sent(path, 512);
        }
        let before = cache.folder_preview_requests.begin(&old);
        let replaced = cache.folder_preview_requests.begin(&new);
        assert_eq!(cache.remap_folder_preview(&old, &new), has_source);
        assert!(!before.is_current() && !replaced.is_current());
        assert!(!cache.has_folder_preview(&old));
        assert_eq!(
            cache.folder_preview_cache.peek(&new).map(|t| t.id()),
            has_source.then_some(source.id())
        );
        for path in [&old, &new] {
            assert!(!cache.should_throttle_folder_preview_request(path, 512));
            assert!(!cache.is_folder_preview_loading(path));
        }
        assert!(cache.folder_preview_requires_validation(&new));
    }
}

#[test]
fn folder_preview_idle_release_cancels_results_before_revisiting_the_folder() {
    let mut cache = CacheManager::new();
    let path = PathBuf::from("folder");
    let previous = cache.folder_preview_requests.begin(&path);
    cache.start_folder_preview_loading(path.clone());
    cache.release_thumbnail_caches_for_idle(1, 1, 1, 0);
    let current = cache.folder_preview_requests.begin(&path);
    assert!(!previous.is_current());
    assert!(current.is_current());
}

#[test]
fn folder_preview_old_result_cannot_finish_new_loading_after_invalidation() {
    let mut cache = CacheManager::new();
    let path = PathBuf::from("folder");
    let old = cache.folder_preview_requests.begin(&path);
    cache.start_folder_preview_loading(path.clone());
    cache.invalidate_folder_preview(&path);
    let new = cache.folder_preview_requests.begin(&path);
    cache.start_folder_preview_loading(path.clone());
    // The result consumer discards invalid tokens before clearing loading state.
    assert!(!old.is_current());
    assert!(new.is_current());
    assert!(cache.is_folder_preview_loading(&path));
}

#[test]
fn folder_preview_timeout_rearms_a_retained_texture_check() {
    let mut cache = CacheManager::new();
    let path = PathBuf::from("folder");
    let texture = egui::Context::default().load_texture(
        "preview",
        egui::ColorImage::filled([16, 16], egui::Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    cache.put_folder_preview(path.clone(), texture.clone());
    cache.cancel_folder_preview_jobs();
    let job = cache.folder_preview_requests.begin(&path);
    assert!(cache.start_folder_preview_loading(path.clone()));
    cache.note_folder_preview_request_sent(&path, 512);
    cache.folder_preview_loading_started.put(
        path.clone(),
        Instant::now() - FOLDER_PREVIEW_LOADING_STALE_AFTER,
    );
    assert_eq!(cache.prune_stale_folder_preview_loading(), 1);
    assert!(!job.is_current());
    let retained = cache.folder_preview_cache.peek(&path).unwrap();
    assert_eq!(retained.id(), texture.id());
    assert!(retained.needs_recheck());
}

#[test]
fn folder_preview_stale_loading_retries_cancel_the_previous_job() {
    let mut cache = CacheManager::new();
    let path = PathBuf::from("folder");
    let old = cache.folder_preview_requests.begin(&path);
    cache.start_folder_preview_loading(path.clone());
    cache.folder_preview_loading_started.put(
        path.clone(),
        Instant::now() - FOLDER_PREVIEW_LOADING_STALE_AFTER,
    );
    assert_eq!(cache.prune_stale_folder_preview_loading(), 1);
    assert!(!old.is_current());
    assert!(cache.folder_preview_requests.begin(&path).is_current());
}
