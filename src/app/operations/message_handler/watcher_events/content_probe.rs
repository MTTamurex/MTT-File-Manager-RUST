use super::*;

// Own the listing path across size invalidations and move it into the request.
fn content_probe_request_path(view: &str) -> Option<PathBuf> {
    listing_probe_path(view).map(std::borrow::Cow::into_owned)
}

impl ImageViewerApp {
    /// NTFS watchers observe listing changes, not every recursive size change.
    /// Reuse the background worker for index-only checks in the focused pane.
    pub(super) fn maybe_send_indexed_folder_size_probe(&mut self) {
        if self.is_loading_folder
            || self.file_operation_state.file_ops_in_progress > 0
            || self.layout.saved_is_minimized
            || self.thumbnail_scroll_is_settling()
            || self.folder_size_state.content_probe_pending.is_some()
            || self.watcher_fallback_last_probe.elapsed() < INACTIVE_PANEL_PROBE_INTERVAL
            || (self.minimized_duration_secs >= 10.0
                && self.last_restore_time.elapsed() < Duration::from_secs(8))
        {
            return;
        }

        let Some(path) = content_probe_request_path(&self.navigation_state.current_path) else {
            return;
        };
        if crate::infrastructure::onedrive::is_cloud_sync_path(&path) {
            return;
        }
        let now = Instant::now();
        self.watcher_fallback_last_probe = now;
        // Unchecked for longer than the service remembers changes: measure
        // again instead of trusting a probe that would find nothing.
        for unverifiable in self.folder_size_state.unverifiable_sizes(&path, now) {
            self.invalidate_folder_size_for_change(&unverifiable, "probe_expired");
        }
        let Some((pending, threshold)) = self.folder_size_state.prepare_content_probe(&path, now)
        else {
            return;
        };
        let request = ConsistencyProbeRequest {
            path,
            is_onedrive: false,
            ui_signature: 0,
            show_hidden_files: self.show_hidden_files,
            mode: ConsistencyProbeMode::FolderContents,
            modified_threshold_secs: threshold,
            folder_cover_states: pending
                .paths
                .iter()
                .cloned()
                .map(|path| (path, None))
                .collect(),
        };
        if self.consistency_probe_tx.send(request).is_ok() {
            self.folder_size_state.content_probe_pending = Some(pending);
        }
    }

    pub(super) fn apply_indexed_folder_size_probe_result(
        &mut self,
        result: ConsistencyProbeResult,
    ) {
        // Folders measured moments ago wait (see `finish_content_probe`): a
        // folder under constant writes must not be reloaded on every probe.
        let now = Instant::now();
        let Some(paths) = self.folder_size_state.finish_content_probe(
            &result.path,
            result.content_check_succeeded,
            &result.changed_folder_contents,
            now,
        ) else {
            return;
        };
        // This mode has no disk listing signature or disappearance information.
        // Never treat it as listing drift. Even after navigation, invalidate the
        // queried cached sizes so returning to that folder cannot reuse old totals.
        if paths.is_empty() {
            return;
        }
        for path in &paths {
            self.invalidate_listing_storage(path, false);
            self.miller_columns.invalidate(path);
            if let Some(snapshot) = self.dual_panel_inactive_state.as_mut() {
                snapshot.miller_columns.invalidate(path);
            }
            self.invalidate_folder_size_for_change(path, "index_change");
        }
        self.invalidate_due_ancestor_sizes(&paths, now);
        super::super::panel_tab_cache::invalidate_cached_panel_tab_listings_for_paths(self, &paths);
        self.ui_ctx.request_repaint();
    }
}

#[cfg(all(test, windows))]
#[test]
fn folder_contents_uses_the_listing_root_for_sizes_and_acknowledgement() {
    use mtt_search_protocol::PATH_MODIFICATION_RETENTION_SECS;
    use std::sync::mpsc;

    let mut sizes = crate::app::init_state_builders::build_folder_size_state(
        Default::default(),
        mpsc::channel().0,
        mpsc::channel().1,
        Default::default(),
        Default::default(),
        mpsc::channel().0,
        mpsc::channel().1,
        Default::default(),
    );
    let child = PathBuf::from(r"D:\Folder");
    sizes.cache_completed_folder_size(child.clone(), 10);
    let now = Instant::now();
    let path = content_probe_request_path("D:").unwrap();
    assert_eq!(path, Path::new(r"D:\"));
    assert!(sizes.content_probe_paths(Path::new("D:")).is_empty());
    let (pending, _) = sizes.prepare_content_probe(&path, now).unwrap();
    assert_eq!(pending.path, path);
    assert_eq!(pending.paths, std::slice::from_ref(&child));
    sizes.content_probe_pending = Some(pending);
    assert!(sizes
        .finish_content_probe(Path::new("D:"), true, &[], now)
        .is_none());
    assert!(sizes.finish_content_probe(&path, true, &[], now).is_some());

    let expired = now + Duration::from_secs(PATH_MODIFICATION_RETENTION_SECS.into());
    assert_eq!(sizes.unverifiable_sizes(&path, expired), [child]);
    assert_eq!(
        content_probe_request_path("D:folder").as_deref(),
        Some(Path::new("D:folder"))
    );
}
