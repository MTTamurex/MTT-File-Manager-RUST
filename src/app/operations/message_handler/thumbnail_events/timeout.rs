use super::{egui, Duration, FileEntry, ImageViewerApp, Instant};
use crate::app::state::FolderLoadError;
use crate::domain::special_paths::is_virtual_path;
use std::sync::Arc;

// A slow worker can resume even after the UI has stopped waiting. Keep its
// prefix out of both tab snapshots and directory caches. Generations follow
// their physical panel across focus swaps; only the two live ones can resume.
type Paused = Vec<(usize, Arc<Vec<FileEntry>>)>;

fn paused<T>(ctx: &egui::Context, f: impl FnOnce(&mut Paused) -> T) -> T {
    ctx.data_mut(|data| f(data.get_temp_mut_or_default(egui::Id::new("paused_folder_streams"))))
}

pub(super) fn stalled(loading: bool, last: Instant, now: Instant, backlog: bool) -> bool {
    loading && !backlog && now.saturating_duration_since(last) > Duration::from_secs(30)
}

pub(super) fn retain_live(ctx: &egui::Context, active: usize, inactive: Option<usize>) {
    paused(ctx, |streams| {
        streams.retain(|(id, _)| *id == active || Some(*id) == inactive);
    });
}

pub(super) fn pause(
    ctx: &egui::Context,
    generation: usize,
    rows: &mut Arc<Vec<FileEntry>>,
    replacing: bool,
) {
    // Before the first batch, all_items may still be the previous listing.
    let mut prefix = std::mem::take(rows);
    if replacing {
        prefix = Arc::default();
    }
    paused(ctx, |streams| streams.push((generation, prefix)));
}

pub(super) fn resume(ctx: &egui::Context, generation: usize) -> Option<Arc<Vec<FileEntry>>> {
    paused(ctx, |streams| {
        let index = streams.iter().position(|(id, _)| *id == generation)?;
        Some(streams.swap_remove(index).1)
    })
}

impl ImageViewerApp {
    pub(super) fn note_stream_progress(&mut self, ctx: &egui::Context, now: Instant) -> bool {
        if !self.is_loading_folder && !is_virtual_path(&self.navigation_state.current_path) {
            // Never apply a suffix on its own after abandoning a paused load.
            let Some(prefix) = resume(ctx, self.generation) else {
                return false;
            };
            self.all_items = prefix;
            self.items_revision = self.items_revision.wrapping_add(1);
            self.loaded_path
                .clone_from(&self.navigation_state.current_path);
            self.folder_load_error = None;
            self.is_loading_folder = true;
        }
        self.loading_started_at = now;
        true
    }

    fn pause_stalled_stream(&mut self, ctx: &egui::Context) {
        if is_virtual_path(&self.navigation_state.current_path) {
            self.is_loading_folder = false;
            self.hold_visible_items_until_load_complete = false;
            return;
        }
        if self.pending_all_items_clear {
            self.capture_stale_items_snapshot();
        }
        let stale = self.stale_items_snapshot.take();
        pause(
            ctx,
            self.generation,
            &mut self.all_items,
            self.pending_all_items_clear,
        );
        // Invalidate queued sorts, but leave the enumeration token live.
        if !self.in_inactive_panel_context {
            self.invalidate_active_items_rebuild();
        }
        self.inactive_final_items_rebuild_pending = false;
        self.clear_incomplete_listing();
        self.stale_items_snapshot = stale;
        self.loaded_path.clear();
        self.folder_load_error = Some(FolderLoadError::other(
            self.navigation_state.current_path.clone().into(),
            "Directory enumeration timed out",
        ));
    }

    pub(super) fn check_stream_timeouts(
        &mut self,
        ctx: &egui::Context,
        now: Instant,
        backlog: bool,
    ) {
        let inactive = self
            .dual_panel_inactive_state
            .as_ref()
            .filter(|_| self.dual_panel_enabled);
        retain_live(ctx, self.generation, inactive.map(|p| p.generation));
        let active_stalled = stalled(
            self.is_loading_folder,
            self.loading_started_at,
            now,
            backlog,
        );
        let inactive_stalled = inactive
            .is_some_and(|p| stalled(p.is_loading_folder, p.loading_started_at, now, backlog));
        if active_stalled {
            self.pause_stalled_stream(ctx);
        }
        if inactive_stalled {
            self.with_inactive_panel(|app| app.pause_stalled_stream(ctx));
        }
        if active_stalled || inactive_stalled {
            self.maybe_clear_pending_deletions();
            ctx.request_repaint();
        }
    }
}
