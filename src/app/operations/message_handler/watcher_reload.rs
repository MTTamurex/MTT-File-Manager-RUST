use super::dual_panel_events::folder_path_for_load;
use super::panel_tab_cache::is_filesystem_panel_path;
use crate::app::dual_panel::ActivePanel;
use crate::app::state::{
    ImageViewerApp, LivenessReload, PendingLivenessProbes, PendingWatcherReload,
    PendingWatcherReloads,
};
use crate::ui::theme;
use std::path::Path;
use std::time::{Duration, Instant};

#[cfg(feature = "notify-watcher")]
mod shared_remove;
#[cfg(test)]
mod tests;

const DEBOUNCE: Duration = Duration::from_millis(theme::AUTO_RELOAD_MS);

#[cfg(feature = "notify-watcher")]
fn replay_pending(
    deferred: &std::collections::VecDeque<crate::app::state::TimestampedNotifyEvent>,
    incoming: &crossbeam_channel::Receiver<crate::app::state::TimestampedNotifyEvent>,
) -> bool {
    !deferred.is_empty() || !incoming.is_empty()
}

pub(super) fn same_reload_folder(a: &Path, b: &Path) -> bool {
    // Follow the loader's root spelling and the watcher's namespace aliases.
    // A case-sensitive sibling is still a different recovery target.
    let key = |text| folder_path_for_load(&crate::domain::file_tag::normalize_tag_path_text(text));
    a == b
        || a.to_str()
            .zip(b.to_str())
            .is_some_and(|(a, b)| key(a) == key(b))
}

fn waiting_for_liveness(probes: &PendingLivenessProbes, view: &str) -> bool {
    probes.iter().flatten().any(|(sent, reload)| {
        *reload == LivenessReload::Queued && same_reload_folder(sent, Path::new(view))
    })
}

impl PendingWatcherReload {
    fn matches(&self, tab_id: usize, generation: usize, view: &str) -> bool {
        if self.tab_id != tab_id || self.generation != generation {
            return false;
        }
        let path = Path::new(view);
        self.path.as_os_str() == path.as_os_str()
            || (is_filesystem_panel_path(view) && same_reload_folder(&self.path, path))
    }
}

fn queue_reload(
    pending: &mut PendingWatcherReloads,
    panel: ActivePanel,
    tab_id: usize,
    generation: usize,
    view: &str,
    now: Instant,
) -> bool {
    let slot = &mut pending[panel as usize];
    if slot
        .as_ref()
        .is_some_and(|p| p.matches(tab_id, generation, view))
        || !is_filesystem_panel_path(view)
    {
        return false;
    }
    *slot = Some(PendingWatcherReload {
        tab_id,
        generation,
        path: view.into(),
        requested_at: now,
    });
    true
}

// Focus swaps keep the listing generation. A new scan or a restored panel
// tab replaces it, even if the new listing has exactly the same path.
fn retain_visible(
    pending: &mut PendingWatcherReloads,
    focused: ActivePanel,
    tab_id: usize,
    current: Option<(&str, usize)>,
    inactive: Option<(&str, usize)>,
) {
    for (panel, view) in [(focused, current), (focused.other(), inactive)] {
        let slot = &mut pending[panel as usize];
        let Some(request) = slot else { continue };
        if !view.is_some_and(|(path, generation)| request.matches(tab_id, generation, path)) {
            *slot = None;
        }
    }
}

fn reload_allowed(
    cooldown: &mut Option<Instant>,
    now: Instant,
    file_ops_in_progress: usize,
    minimized: bool,
) -> bool {
    if cooldown.is_some_and(|until| now >= until) {
        *cooldown = None;
    }
    cooldown.is_none() && file_ops_in_progress == 0 && !minimized
}

// Inputs and results are ordered by focus (current, inactive). Only the
// stored requests are indexed by physical panel.
fn take_due(
    pending: &mut PendingWatcherReloads,
    focused: ActivePanel,
    blocked: [bool; 2],
    now: Instant,
) -> ([bool; 2], Option<Duration>) {
    let mut ready = [false; 2];
    let mut wake_after: Option<Duration> = None;
    for (i, panel) in [focused, focused.other()].into_iter().enumerate() {
        let slot = &mut pending[panel as usize];
        let Some(request) = slot else { continue };
        let elapsed = now.saturating_duration_since(request.requested_at);
        if let Some(wait) = DEBOUNCE.checked_sub(elapsed) {
            // Two deadlines can share a repaint. Re-arm the later deadline
            // when the first panel becomes due.
            wake_after = Some(wake_after.map_or(wait, |previous| previous.min(wait)));
        } else if !blocked[i] {
            ready[i] = true;
            *slot = None;
        }
    }
    (ready, wake_after)
}

#[cfg(feature = "notify-watcher")]
fn overflow_targets<'a>(
    pending: [Option<&Path>; 2],
    current: &Path,
    inactive: Option<&'a Path>,
) -> (bool, Option<&'a Path>) {
    // Focus may have swapped while events were deferred. Follow the folders.
    let affected = |path: &Path| {
        pending
            .iter()
            .flatten()
            .any(|dir| same_reload_folder(dir, path))
            && path.to_str().is_some_and(is_filesystem_panel_path)
    };
    (affected(current), inactive.filter(|path| affected(path)))
}

#[cfg(feature = "notify-watcher")]
fn absorb_overflow_reloads(
    pending: &mut PendingWatcherReloads,
    focused: ActivePanel,
    current: bool,
    inactive: bool,
) {
    if current {
        pending[focused as usize] = None;
    }
    if inactive {
        pending[focused.other() as usize] = None;
    }
}

impl ImageViewerApp {
    pub(super) fn queue_current_watcher_reload(&mut self, now: Instant) -> bool {
        !self.navigation_state.is_computer_view
            && !self.navigation_state.is_recycle_bin_view
            && queue_reload(
                &mut self.pending_auto_reload,
                self.dual_panel_active,
                self.tab_manager.active().id,
                self.generation,
                &self.navigation_state.current_path,
                now,
            )
    }

    pub(super) fn cancel_current_watcher_reload(&mut self) {
        self.pending_auto_reload[self.dual_panel_active as usize] = None;
    }

    #[cfg(feature = "notify-watcher")]
    pub(super) fn live_overflow_targets(&self) -> (bool, Option<&Path>) {
        overflow_targets(
            [
                self.watcher_overflow_reload_for.as_deref(),
                self.watcher_overflow_reload_inactive_for.as_deref(),
            ],
            Path::new(&self.navigation_state.current_path),
            self.dual_panel_inactive_state
                .as_ref()
                .filter(|_| self.dual_panel_enabled)
                .map(|panel| Path::new(&panel.path)),
        )
    }

    pub(super) fn apply_watcher_reload_policy(&mut self) {
        let focused = self.dual_panel_active;
        if self.pending_auto_reload.iter().any(Option::is_some) {
            let nav = &self.navigation_state;
            let current = (!nav.is_computer_view && !nav.is_recycle_bin_view)
                .then_some((nav.current_path.as_str(), self.generation));
            let inactive = self
                .dual_panel_inactive_state
                .as_ref()
                .filter(|p| {
                    self.dual_panel_enabled && !p.is_computer_view && !p.is_recycle_bin_view
                })
                .map(|p| (p.path.as_str(), p.generation));
            retain_visible(
                &mut self.pending_auto_reload,
                focused,
                self.tab_manager.active().id,
                current,
                inactive,
            );
        }
        let pending = self.pending_auto_reload.iter().any(Option::is_some);

        if self.skip_next_auto_reload {
            self.skip_next_auto_reload = false;
            if !pending {
                #[cfg(debug_assertions)]
                log::debug!("[DEBUG] Skipping auto-reload - UI already updated by smart delete");
            } else {
                #[cfg(debug_assertions)]
                log::debug!(
                    "[DEBUG] Smart delete skip ignored because another watcher event already scheduled a reload"
                );
            }
        }

        #[cfg(feature = "notify-watcher")]
        let overflow = self.watcher_overflow_reload_for.is_some()
            || self.watcher_overflow_reload_inactive_for.is_some();
        #[cfg(not(feature = "notify-watcher"))]
        let overflow = false;

        // An unrelated operation can finish without refreshing either pane.
        // Keep its cooldown, and let only a replacement load retire a request.
        let now = Instant::now();
        if !reload_allowed(
            &mut self.watcher_cooldown_until,
            now,
            self.file_operation_state.file_ops_in_progress,
            self.layout.saved_is_minimized,
        ) {
            if let Some(until) = self.watcher_cooldown_until.filter(|_| pending || overflow) {
                let remaining = until.saturating_duration_since(now);
                self.ui_ctx
                    .request_repaint_after(remaining + Duration::from_millis(50));
            }
            return;
        }

        let current_blocked = self.is_loading_folder
            || waiting_for_liveness(
                &self.pending_liveness_probes,
                &self.navigation_state.current_path,
            );
        // Replay retained notifications first. Their normal reload requests
        // can then be satisfied by the same full scan as the lost events.
        #[cfg(feature = "notify-watcher")]
        if overflow {
            if replay_pending(&self.deferred_fs_events, &self.fs_event_receiver) {
                self.ui_ctx.request_repaint();
                return;
            }
            if current_blocked && self.live_overflow_targets().0 {
                return;
            }
            if self.last_auto_reload.elapsed() <= DEBOUNCE {
                self.ui_ctx
                    .request_repaint_after(Duration::from_millis(theme::AUTO_RELOAD_MS + 25));
                return;
            }

            let (affected, inactive) = self.live_overflow_targets();
            let current = affected
                && !self.navigation_state.is_recycle_bin_view
                && !self.navigation_state.is_computer_view;
            let inactive = inactive.map(Path::to_owned);
            absorb_overflow_reloads(
                &mut self.pending_auto_reload,
                focused,
                current,
                inactive.is_some(),
            );
            self.watcher_overflow_reload_for = None;
            self.watcher_overflow_reload_inactive_for = None;
            // A tab can be saved again between the first loss and the last
            // retained event, including when the user switches workspaces.
            self.invalidate_all_inactive_panel_tab_snapshots();
            // A transfer reload may have acknowledged the first loss. Finish
            // invalidating before either pane observes the new generation.
            // reload_inactive_panel_if_matches invalidates its own path.
            if current
                && !inactive.as_deref().is_some_and(|path| {
                    same_reload_folder(path, Path::new(&self.navigation_state.current_path))
                })
            {
                let path = folder_path_for_load(&self.navigation_state.current_path);
                self.invalidate_listing_storage(&path, false);
            }
            if let Some(path) = inactive {
                self.reload_inactive_panel_if_matches(&[&path]);
                self.last_auto_reload = Instant::now();
            }
            if current {
                self.loaded_path.clear();
                log::info!(
                    "[FS-WATCH] Overflow-coalesced reload for {:?} (dropped events during storm)",
                    self.navigation_state.current_path
                );
                self.reload_current_folder_preserving_icon_cache();
                self.last_auto_reload = Instant::now();
            }
        }

        if !pending {
            return;
        }

        let now = Instant::now();
        let inactive_blocked = self.dual_panel_inactive_state.as_ref().is_some_and(|p| {
            p.is_loading_folder || waiting_for_liveness(&self.pending_liveness_probes, &p.path)
        });
        let ([current, inactive], wake_after) = take_due(
            &mut self.pending_auto_reload,
            focused,
            [current_blocked, inactive_blocked],
            now,
        );
        // Watcher events already invalidated the listing. Refresh just the
        // affected panel without clearing the shared thumbnail/icon caches.
        if inactive {
            self.with_inactive_panel(Self::reload_folder_for_inactive);
        }
        if current {
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }
        if current || inactive {
            self.last_auto_reload = now;
        }

        if let Some(wait) = wake_after {
            self.ui_ctx
                .request_repaint_after(wait + Duration::from_millis(25));
        }
    }
}
