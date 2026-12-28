//! Resume deferred work when each panel's scroll settles.
use crate::app::state::{
    visible_items_for_snapshot, ImageViewerApp, THUMBNAIL_SCROLL_SETTLING_DURATION,
};
use crate::application::grouping::is_grouping_rendered;
use crate::domain::file_entry::FileEntry;
use crate::ui::cache::FxHashSet;
use eframe::egui;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// egui anticipates timed requests by one predicted frame. For a cooldown
/// that frame would still be blocked and could schedule another immediate pass.
#[track_caller]
pub(crate) fn request_after_delay(ctx: &egui::Context, delay: Duration) {
    let predicted = ctx.input(|i| Duration::try_from_secs_f32(i.predicted_dt).unwrap_or_default());
    ctx.request_repaint_after(delay.saturating_add(predicted));
}

pub(super) fn after_panels(app: &ImageViewerApp, ctx: &egui::Context, frame_start: Instant) {
    // A row that just came into view skips its normal request if the pixels
    // are already queued. Recheck only a parked queue, without copying paths.
    if app.thumbnail_uploads_waiting_for_scroll
        && !app.pending_thumbnails.is_empty()
        && (!app.thumbnail_scroll_is_settling() || visible_upload(app))
    {
        ctx.request_repaint();
        return;
    }
    request(
        ctx,
        frame_start,
        Instant::now(),
        app.last_scroll_time,
        app.inactive_panel_scroll_time(),
    );
}

fn visible_upload(app: &ImageViewerApp) -> bool {
    let pending = &app.cache_manager.pending_upload_set;
    let selected = app.preview_panel_visible()
        && app.multi_selection.len() <= 1
        && app
            .selected_file
            .as_ref()
            .is_some_and(|file| pending.contains(&file.path));
    selected
        || panel_has_pending(
            pending,
            &app.items,
            app.visible_index_range,
            is_grouping_rendered(app.view_mode, &app.group_projection)
                .then_some(&app.visible_group_paths),
        )
        || (app.dual_panel_enabled
            && app.dual_panel_inactive_state.as_ref().is_some_and(|panel| {
                panel_has_pending(
                    pending,
                    visible_items_for_snapshot(panel),
                    panel.visible_index_range,
                    is_grouping_rendered(panel.view_mode, &panel.group_projection)
                        .then_some(&panel.visible_group_paths),
                )
            }))
}

fn panel_has_pending(
    pending: &FxHashSet<PathBuf>,
    items: &[FileEntry],
    range: Option<(usize, usize)>,
    grouped: Option<&[(usize, PathBuf)]>,
) -> bool {
    if let Some(paths) = grouped {
        return paths.iter().any(|(_, path)| pending.contains(path));
    }
    range
        .and_then(|(first, last)| items.get(first..last.saturating_add(1).min(items.len())))
        .is_some_and(|rows| rows.iter().any(|row| pending.contains(&row.path)))
}

fn request(
    ctx: &egui::Context,
    frame_start: Instant,
    now: Instant,
    active: Instant,
    inactive: Option<Instant>,
) {
    // Uploads ran before panel input. A deadline crossed during this frame
    // still needs one more pass, even if the other panel is moving.
    let deadline = std::iter::once(active)
        .chain(inactive)
        .map(|last| last + THUMBNAIL_SCROLL_SETTLING_DURATION)
        .filter(|&deadline| deadline > frame_start)
        .min();
    if let Some(deadline) = deadline {
        request_after_delay(ctx, deadline.saturating_duration_since(now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle_context() -> egui::Context {
        let ctx = egui::Context::default();
        for _ in 0..5 {
            let _ = ctx.run_ui(Default::default(), |_| {});
        }
        ctx
    }

    #[test]
    fn short_cooldown_after_scroll_waits_for_the_actual_deadline() {
        let ctx = idle_context();
        let now = Instant::now();
        let last_scroll = now - THUMBNAIL_SCROLL_SETTLING_DURATION;
        let output = ctx.run_ui(Default::default(), |ui| {
            request_after_delay(ui.ctx(), Duration::from_millis(9));
            request_after_delay(ui.ctx(), Duration::from_millis(4));
            request(ui.ctx(), now, now, last_scroll, None);
        });
        assert_eq!(
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
            Duration::from_millis(4)
        );
    }

    #[test]
    fn parked_pixels_become_eligible_when_a_row_enters_either_view() {
        let items = ["a.jpg", "b.jpg"].map(|name| FileEntry::from_path(name.into(), false));
        let pending = FxHashSet::from_iter([items[1].path.clone()]);
        let check = |range, grouped| panel_has_pending(&pending, &items, range, grouped);
        assert!(!check(Some((0, 0)), None));
        assert!(check(Some((1, usize::MAX)), None));
        assert!(!check(Some((0, 1)), Some(&[])));
        let grouped = [(1, items[1].path.clone())];
        assert!(check(None, Some(&grouped)));
    }

    #[test]
    fn each_panel_resumes_once_even_when_a_deadline_passes_during_paint() {
        let ctx = idle_context();
        let active = Instant::now();
        let inactive = active - Duration::from_millis(100);
        let first = inactive + THUMBNAIL_SCROLL_SETTLING_DURATION;
        let second = active + THUMBNAIL_SCROLL_SETTLING_DURATION;
        let run = |start, now| {
            let output = ctx.run_ui(Default::default(), |ui| {
                request(ui.ctx(), start, now, active, Some(inactive));
            });
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        assert_eq!(run(active, active), first - active);
        let early = first - Duration::from_millis(1);
        assert_eq!(run(early, early), Duration::from_millis(1));
        assert_eq!(run(early, first), Duration::ZERO);
        assert_eq!(run(first, first), second - first);
        assert_eq!(run(second, second), Duration::MAX);
    }

    #[test]
    fn renewed_scroll_uses_the_latest_input_and_preserves_earlier_requests() {
        let ctx = idle_context();
        let start = Instant::now();
        let moved = start + Duration::from_millis(50);
        let run = |other| {
            let output = ctx.run_ui(Default::default(), |ui| {
                if let Some(delay) = other {
                    ui.ctx().request_repaint_after(delay);
                }
                request(ui.ctx(), start, moved, moved, None);
            });
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        assert_eq!(run(None), THUMBNAIL_SCROLL_SETTLING_DURATION);
        let earlier = run(Some(Duration::from_millis(100)));
        assert!(earlier > Duration::ZERO && earlier < Duration::from_millis(100));
        assert_eq!(run(Some(Duration::ZERO)), Duration::ZERO);
    }
}
