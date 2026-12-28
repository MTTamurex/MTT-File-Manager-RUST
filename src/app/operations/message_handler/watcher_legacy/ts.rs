//! Retire TS classifications and pixels when a watched path changes type.
use super::{may_change_folder_totals, ImageViewerApp, Instant, Path, PathBuf};
use crate::infrastructure::windows::{file_flags, mpeg_ts::has_ts_extension};
use notify::event::{AccessKind, AccessMode};
use notify::EventKind;

pub(super) fn read_only_event(kind: EventKind, path: &Path) -> bool {
    let read_only = match kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => false,
        EventKind::Access(_) => true,
        _ => !may_change_folder_totals(kind),
    };
    read_only && has_ts_extension(path)
}

/// Invalidate both names before batched removal and inactive-pane early exits.
pub(super) fn invalidate_signatures(app: &mut ImageViewerApp, paths: &[PathBuf]) {
    for path in paths.iter().filter(|path| has_ts_extension(path)) {
        app.invalidate_metadata_for_path(&ImageViewerApp::clean_path(path));
    }
}

#[test]
fn signature_reads_do_not_restart_the_write_guard() {
    use notify::event::{MetadataKind, ModifyKind};
    let file = Path::new("file.TS");
    for kind in [
        EventKind::Access(AccessKind::Read),
        EventKind::Access(AccessKind::Close(AccessMode::Read)),
        EventKind::Modify(ModifyKind::Metadata(MetadataKind::AccessTime)),
    ] {
        assert!(read_only_event(kind, file));
    }
    assert!(!read_only_event(
        EventKind::Access(AccessKind::Close(AccessMode::Write)),
        file
    ));
    assert!(!read_only_event(EventKind::Modify(ModifyKind::Any), file));
}

impl ImageViewerApp {
    pub(super) fn record_watched_write(&mut self, path: &PathBuf, received_at: Instant) {
        file_flags::mark_recent_write_activity_at(path, received_at);
        // Completed copies already remapped the caches. Their delayed
        // notifications do not establish write activity.
        if !file_flags::has_watched_ts_write(path) {
            return;
        }
        self.disk_cache.invalidate_ts_thumbnail(path);
        // A bulk extraction can fail before either pane has requested pixels.
        if self.cache_manager.has_thumbnail_state(path)
            || crate::workers::thumbnail::is_known_failure(path)
        {
            self.invalidate_thumbnail_paths([path]);
        }
        if self
            .selected_file
            .as_ref()
            .is_some_and(|file| file.path == *path)
        {
            self.selected_thumbnail = None;
        }
        if let Some(panel) = self.dual_panel_inactive_state.as_mut() {
            if panel
                .selected_file
                .as_ref()
                .is_some_and(|file| file.path == *path)
            {
                panel.selected_thumbnail = None;
                panel.selected_metadata = None;
            }
        }
    }
}
