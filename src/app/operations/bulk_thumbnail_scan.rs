//! Queues thumbnails for every media file under the current folder, off the UI thread.
use crate::app::ImageViewerApp;

impl ImageViewerApp {
    /// True while a scan walks folders or its queued thumbnails are still being made;
    /// the status bar refreshes `bulk_thumbnail_was_scanning` every frame.
    pub(crate) fn bulk_thumbnail_scan_busy(&self) -> bool {
        self.bulk_thumbnail_was_scanning
            || self
                .bulk_thumbnail_scanning
                .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn start_bulk_thumbnail_scan(&mut self) {
        if crate::domain::special_paths::is_virtual_path(&self.navigation_state.current_path) {
            return;
        }
        let root = std::path::PathBuf::from(&self.navigation_state.current_path);
        let queue = self.thumbnail_queue.clone();
        let generation = self.generation;
        let scanning_flag = self.bulk_thumbnail_scanning.clone();
        let total_flag = self.bulk_thumbnail_total.clone();
        let completed_flag = self.bulk_thumbnail_completed.clone();
        let session_flag = self.bulk_thumbnail_session.clone();
        let progress_state = self.bulk_thumbnail_progress.clone();
        let ctx_clone = self.ui_ctx.clone();
        let disk_cache = self.disk_cache.clone();
        let bulk_session = session_flag
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .wrapping_add(1);
        let is_virtual_drive = crate::infrastructure::io_priority::is_virtual_drive_path(&root);

        scanning_flag.store(true, std::sync::atomic::Ordering::Relaxed);
        total_flag.store(0, std::sync::atomic::Ordering::Relaxed);
        completed_flag.store(0, std::sync::atomic::Ordering::Relaxed);
        crate::workers::thumbnail::begin_bulk_thumbnail_progress(
            &progress_state,
            &root,
            bulk_session,
        );
        self.ui_ctx.request_repaint();

        std::thread::Builder::new()
            .name("bulk-thumbnail-scan".into())
            .spawn(move || {
                use crate::infrastructure::windows::is_media_extension;
                use crate::workers::thumbnail::ThumbnailPriority;

                const MAX_BULK_THUMBNAIL_PENDING: usize = 4096;
                const BULK_THUMBNAIL_BACKPRESSURE_SLEEP: std::time::Duration =
                    std::time::Duration::from_millis(8);

                for entry in walkdir::WalkDir::new(&root)
                    .follow_links(false)
                    .into_iter()
                    .filter_map(|e| e.ok())
                {
                    if session_flag.load(std::sync::atomic::Ordering::Relaxed) != bulk_session
                        || !scanning_flag.load(std::sync::atomic::Ordering::Relaxed)
                    {
                        break; // Cancelled
                    }
                    if !entry.file_type().is_file() {
                        continue;
                    }
                    let path = entry.path();
                    let ext = match path.extension().and_then(|e| e.to_str()) {
                        Some(e) => e.to_lowercase(),
                        None => continue,
                    };
                    if !is_media_extension(&ext) {
                        continue;
                    }
                    // Skip if already cached in disk_cache
                    let modified = entry
                        .metadata()
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                    if disk_cache
                        .get(path, modified)
                        .is_some_and(|entry| entry.satisfies_request(512))
                    {
                        continue;
                    }

                    while queue.pending_count() >= MAX_BULK_THUMBNAIL_PENDING {
                        if session_flag.load(std::sync::atomic::Ordering::Relaxed) != bulk_session
                            || !scanning_flag.load(std::sync::atomic::Ordering::Relaxed)
                        {
                            break;
                        }
                        std::thread::sleep(BULK_THUMBNAIL_BACKPRESSURE_SLEEP);
                    }
                    if session_flag.load(std::sync::atomic::Ordering::Relaxed) != bulk_session
                        || !scanning_flag.load(std::sync::atomic::Ordering::Relaxed)
                    {
                        break;
                    }

                    crate::workers::thumbnail::set_bulk_thumbnail_current_file(
                        &progress_state,
                        path,
                        bulk_session,
                    );
                    queue.push_bulk_scan(
                        path.to_path_buf(),
                        generation,
                        512,
                        ThumbnailPriority::Prefetch,
                        modified
                            .duration_since(std::time::SystemTime::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs(),
                        bulk_session,
                    );
                    if session_flag.load(std::sync::atomic::Ordering::Relaxed) != bulk_session
                        || !scanning_flag.load(std::sync::atomic::Ordering::Relaxed)
                    {
                        queue.cancel_bulk_scan_session(bulk_session);
                        break;
                    }
                    total_flag.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    // Throttle traversal on virtual drives (Cryptomator/WinFsp)
                    // to reduce metadata I/O pressure on the FUSE driver.
                    if is_virtual_drive {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                }
                if session_flag.load(std::sync::atomic::Ordering::Relaxed) == bulk_session {
                    scanning_flag.store(false, std::sync::atomic::Ordering::Relaxed);
                }
                let final_total = total_flag.load(std::sync::atomic::Ordering::Relaxed);
                log::info!(
                    "Bulk thumbnail scan complete: {} files queued from {:?}",
                    final_total,
                    root
                );
                ctx_clone.request_repaint();
            })
            .ok();
    }
}
