use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use super::dual_panel::{ActivePanel, PanelSnapshot};
use crate::domain::folder_lock::FolderLock;
use crate::domain::special_paths::{is_virtual_path, COMPUTER_VIEW_ID};
use crate::infrastructure::diagnostic_logger::{
    diag_info, field_duration_ms, field_label, field_u64,
};
use crate::infrastructure::onedrive;
use crate::tabs::DualPanelTabs;

mod legacy_panels;
#[cfg(test)]
mod panel_tests;

#[derive(Debug, PartialEq, Eq)]
enum InitialListing {
    Empty,
    Virtual,
    Current,
    InFlight,
    Request,
}

fn initial_listing(path: &str, loaded_path: &str, loading: bool) -> InitialListing {
    if path.is_empty() {
        InitialListing::Empty
    } else if is_virtual_path(path) {
        InitialListing::Virtual
    } else if path != loaded_path {
        InitialListing::Request
    } else if loading {
        InitialListing::InFlight
    } else {
        InitialListing::Current
    }
}

fn panel_listing(panel: &PanelSnapshot) -> InitialListing {
    initial_listing(&panel.path, &panel.loaded_path, panel.is_loading_folder)
}

fn prepare_startup_panels(
    tabs: Option<&mut DualPanelTabs>,
    active: ActivePanel,
    shell_pending: bool,
    locks: &HashMap<String, FolderLock>,
) -> Option<(PanelSnapshot, PanelSnapshot, InitialListing)> {
    let tabs = tabs?;
    // Resuming a focused pin can install the Miller watches during enable.
    // Both startup paths must already see the other pane's final view.
    let other = &mut tabs.panel_mut(active.other()).active_mut()?.snapshot;
    other.apply_startup_folder_lock(locks);

    // Explorer can replace the focused pin, but never the other pane.
    if !shell_pending {
        return None;
    }
    let pinned = tabs.panel(active).pinned_snapshot_for_resume()?;
    if is_virtual_path(&pinned.path) || pinned.path.is_empty() {
        return None;
    }
    let other = &tabs.panel(active.other()).active()?.snapshot;
    Some((pinned, other.clone(), panel_listing(other)))
}

impl super::ImageViewerApp {
    pub(super) fn enable_startup_panels(&mut self, shell_pending: bool) {
        let Some((pinned, other, other_listing)) = prepare_startup_panels(
            self.tab_manager.active_mut().dual_panel_tabs.as_mut(),
            self.dual_panel_active,
            shell_pending,
            &self.folder_locks,
        ) else {
            self.dual_panel_enable_for_restore();
            return;
        };

        // restore_panel_tabs created empty snapshots with independent tokens.
        // Keep the pin as the source (also the fallback if the strip is full).
        self.dual_panel_enabled = true;
        self.dual_panel_inactive_state = Some(other);
        pinned.apply_to(self);
        self.sync_thumbnail_generation_gate();
        self.apply_folder_lock_on_tab_restore();
        // As in normal restore, start the other folder before focus can change.
        // Reveal assumes the focused filesystem pane already has a request.
        if other_listing == InitialListing::Request {
            self.with_inactive_panel(Self::load_folder_for_inactive);
        }
        self.sync_to_tab();
    }

    /// The active tab and both panes have their final paths. Let the normal
    /// generation-aware loader run during the hidden geometry and font passes.
    pub(super) fn start_initial_folder(&mut self, init_started: Instant) {
        let action = initial_listing(
            &self.navigation_state.current_path,
            &self.loaded_path,
            self.is_loading_folder,
        );
        if !matches!(action, InitialListing::Empty | InitialListing::Virtual) {
            self.request_initial_dates();
        }
        if action == InitialListing::Request {
            self.watch_current_folder();
            self.load_folder(false);
        }

        let submissions = self.startup_listings.take().unwrap_or_default();
        let outcome =
            |success| submissions.result(self.generation, &self.folder_load_generation, success);
        let (result, request) = match action {
            InitialListing::Empty => ("empty", None),
            InitialListing::Virtual => ("virtual", None),
            InitialListing::Current => ("current", None),
            InitialListing::InFlight => outcome("already_loading"),
            InitialListing::Request if self.loaded_path == self.navigation_state.current_path => {
                outcome("requested")
            }
            InitialListing::Request => ("skipped", None),
        };
        log_initial_listing(init_started, result, request);
    }

    fn request_initial_dates(&mut self) {
        use super::folder_timestamp_state::{ReadLane, RefreshReason};

        let path = &self.navigation_state.current_path;
        let folder = std::path::Path::new(path);
        if crate::domain::network_path::unc_server_name(path).is_none() {
            // Preserve startup dates for shares as well as local folders.
            // Keep shares and unknown volumes off the local queue without
            // probing a drive on the main thread.
            let lane = match crate::infrastructure::io_priority::try_is_virtual(folder) {
                Some(false) => ReadLane::Local,
                _ => ReadLane::Virtual,
            };
            self.folder_timestamps
                .request(folder, RefreshReason::Missing, Instant::now(), lane);
        }
    }
}

fn log_initial_listing(init_started: Instant, result: &'static str, request: Option<Instant>) {
    let elapsed = super::startup_timeline::elapsed_ms();
    log::info!("[STARTUP-TIMELINE] initial listing result={result} t_ms={elapsed}");
    diag_info(
        "startup",
        "initial_listing",
        &[
            field_label("result", result),
            field_u64("t_ms", elapsed.try_into().unwrap_or(u64::MAX)),
        ],
    );

    if let Some(started) = request.filter(|&time| time >= init_started) {
        let delay = started.duration_since(init_started);
        let request_ms = super::startup_timeline::elapsed_ms_at(started);
        log::info!(
            "[STARTUP-TIMELINE] listing request result={result} t_ms={request_ms} init_to_request_ms={}",
            delay.as_millis()
        );
        diag_info(
            "startup",
            "listing_request",
            &[
                field_label("result", result),
                field_u64("t_ms", request_ms.try_into().unwrap_or(u64::MAX)),
                field_duration_ms("init_to_request_ms", delay),
            ],
        );
    }
}

pub(crate) fn is_valid_startup_folder_path(path: &str) -> bool {
    if path == COMPUTER_VIEW_ID || crate::domain::special_paths::is_tag_view_path(path) {
        return true;
    }

    if path.is_empty() || path.starts_with("shell:") || is_virtual_path(path) {
        return false;
    }

    if crate::infrastructure::windows::network_locations::is_network_target(std::path::Path::new(
        path,
    )) {
        return true; // Availability is checked by the background share loader.
    }

    // fast_is_dir rejects INVALID_FILE_ATTRIBUTES as well as files.
    onedrive::fast_is_dir(std::path::Path::new(path))
}

pub(crate) fn is_valid_saved_tab_path(path: &str) -> bool {
    if path == crate::domain::special_paths::RECYCLE_BIN_VIEW_ID {
        return true;
    }

    let path_buf = PathBuf::from(path);
    if let Some((archive_file, _)) = crate::domain::file_entry::split_archive_path(&path_buf) {
        if onedrive::fast_path_exists(&archive_file) && !onedrive::fast_is_dir(&archive_file) {
            return true;
        }
    }
    if path_buf
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(crate::domain::file_entry::is_archive_extension)
        && onedrive::fast_path_exists(&path_buf)
        && !onedrive::fast_is_dir(&path_buf)
    {
        return true;
    }

    is_valid_startup_folder_path(path)
}

pub(crate) fn validate_requested_folder(folder: PathBuf) -> Result<String, ()> {
    if let Some(target) =
        crate::infrastructure::windows::network_locations::resolve_network_location_target(&folder)
    {
        return Ok(target.to_string_lossy().into_owned());
    }
    let path = folder.to_string_lossy().into_owned();
    is_valid_startup_folder_path(&path)
        .then_some(path)
        .ok_or(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::special_paths::{search_view_path, tag_view_path, RECYCLE_BIN_VIEW_ID};
    use crate::tabs::test_panel_snapshot;

    #[test]
    fn initial_listing_skips_empty_and_virtual_views_even_with_a_previous_load() {
        assert_eq!(initial_listing("", "", false), InitialListing::Empty);
        for path in [
            COMPUTER_VIEW_ID,
            RECYCLE_BIN_VIEW_ID,
            &tag_view_path(1),
            &search_view_path(2, r"C:\"),
        ] {
            assert_eq!(initial_listing(path, r"D:\", true), InitialListing::Virtual);
            assert_eq!(initial_listing(path, path, true), InitialListing::Virtual);
        }
    }

    #[test]
    fn only_the_final_listing_can_satisfy_the_startup_request() {
        for path in [r"C:\", r"\\server", r"\\server\share", r"D:\sample.zip"] {
            assert_eq!(initial_listing(path, "", false), InitialListing::Request);
            assert_eq!(initial_listing(path, r"E:\", true), InitialListing::Request);
            assert_eq!(initial_listing(path, path, true), InitialListing::InFlight);
            assert_eq!(initial_listing(path, path, false), InitialListing::Current);
        }
    }

    #[test]
    fn shell_keeps_the_focused_pin_as_fallback_without_changing_pane_selection() {
        let locks = HashMap::new();
        for active in [ActivePanel::Left, ActivePanel::Right] {
            let restored = |path: &str| {
                let mut snapshot = test_panel_snapshot(path);
                snapshot.loaded_path.clear();
                snapshot
            };
            let mut tabs = DualPanelTabs::new(restored(r"C:\"), restored(r"D:\"));
            let mut target = restored(r"E:\");
            target.active_tag_filter = Some(7);
            let index = tabs.add_tab(active, target).unwrap();
            assert!(prepare_startup_panels(Some(&mut tabs), active, true, &locks).is_none());
            tabs.panel_mut(active).active_mut().unwrap().pinned = true;
            assert!(prepare_startup_panels(Some(&mut tabs), active, false, &locks).is_none());

            while tabs.can_add_tab() {
                tabs.add_background_tab(active, restored(r"F:\")).unwrap();
            }
            assert!(tabs.add_tab(active, restored(r"G:\")).is_none());
            let (pinned, other, listing) =
                prepare_startup_panels(Some(&mut tabs), active, true, &locks).unwrap();
            assert_eq!(listing, InitialListing::Request);
            assert_eq!(tabs.panel(active).active_tab, index);
            assert!(tabs.panel(active).active().unwrap().pinned);
            assert_eq!(pinned.active_tag_filter, Some(7));
            assert_eq!(pinned.path, r"E:\");
            assert_eq!(
                other.path,
                tabs.panel(active.other()).active().unwrap().snapshot.path
            );
            assert!(!std::sync::Arc::ptr_eq(
                &pinned.folder_load_generation,
                &other.folder_load_generation
            ));
            assert!(other.loaded_path.is_empty() && !other.is_loading_folder);
            assert_eq!(
                initial_listing(&pinned.path, &pinned.loaded_path, pinned.is_loading_folder),
                InitialListing::Request
            );
        }
    }

    #[test]
    fn shell_starts_only_unrequested_physical_folders_in_the_other_pane() {
        let locks = HashMap::new();
        let tag = tag_view_path(1);
        let search = search_view_path(2, r"D:\");
        for active in [ActivePanel::Left, ActivePanel::Right] {
            let mut tabs =
                DualPanelTabs::new(test_panel_snapshot(r"C:\"), test_panel_snapshot(r"D:\"));
            let pin = tabs.panel_mut(active).active_mut().unwrap();
            pin.pinned = true;
            pin.snapshot.loaded_path.clear();
            for (path, loaded, loading, expected) in [
                (r"\\server\share", "", false, InitialListing::Request),
                (r"D:\", r"D:\", true, InitialListing::InFlight),
                (r"D:\", r"D:\", false, InitialListing::Current),
                (COMPUTER_VIEW_ID, "", false, InitialListing::Virtual),
                (RECYCLE_BIN_VIEW_ID, "", false, InitialListing::Virtual),
                (tag.as_str(), "", false, InitialListing::Virtual),
                (search.as_str(), "", false, InitialListing::Virtual),
                ("", "", false, InitialListing::Empty),
            ] {
                let mut other = test_panel_snapshot(path);
                other.loaded_path = loaded.to_owned();
                other.is_loading_folder = loading;
                tabs.panel_mut(active.other())
                    .sync_active_snapshot(other, true);
                let (pin, other, listing) =
                    prepare_startup_panels(Some(&mut tabs), active, true, &locks).unwrap();
                assert_eq!(listing, expected);
                assert_eq!(other.path, path);
                assert!(pin.loaded_path.is_empty() && !pin.is_loading_folder);
            }
        }
    }

    #[test]
    fn shell_leaves_virtual_pins_to_normal_view_restoration() {
        let locks = HashMap::new();
        let mut tabs = DualPanelTabs::new(
            test_panel_snapshot(COMPUTER_VIEW_ID),
            test_panel_snapshot(&tag_view_path(1)),
        );
        for active in [ActivePanel::Left, ActivePanel::Right] {
            tabs.panel_mut(active).active_mut().unwrap().pinned = true;
            assert!(prepare_startup_panels(Some(&mut tabs), active, true, &locks).is_none());
        }
    }

    #[test]
    fn network_server_tabs_restore_without_filesystem_attributes() {
        for path in [r"\\server", r"\\server\"] {
            assert!(super::is_valid_startup_folder_path(path));
            assert!(is_valid_saved_tab_path(path));
        }
    }

    #[test]
    fn saved_tabs_accept_existing_archive_roots_and_entries() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("sample.zip");
        std::fs::write(&archive, b"archive").unwrap();
        let archive_path = archive.to_string_lossy().into_owned();
        let archive_entry = format!(r"{archive_path}\folder");

        assert!(is_valid_saved_tab_path(&archive_path));
        assert!(is_valid_saved_tab_path(&archive_entry));
    }

    #[test]
    fn saved_tabs_reject_missing_archive_files() {
        let temp = tempfile::tempdir().unwrap();
        let archive_entry = temp.path().join("missing.zip").join("folder");
        let directory_named_like_archive = temp.path().join("folder.zip");
        std::fs::create_dir(&directory_named_like_archive).unwrap();
        let directory_inside_archive_named_folder = directory_named_like_archive.join("inside");
        std::fs::create_dir(&directory_inside_archive_named_folder).unwrap();

        assert!(!is_valid_saved_tab_path(&archive_entry.to_string_lossy()));
        assert!(is_valid_saved_tab_path(
            &directory_named_like_archive.to_string_lossy()
        ));
        assert!(is_valid_saved_tab_path(
            &directory_inside_archive_named_folder.to_string_lossy()
        ));
    }
}
