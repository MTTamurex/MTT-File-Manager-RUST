//! Only opening a listing can suspend the grid. Scrolling keeps the existing
//! rows and the scrollbar active while preparing the next rows.
use super::{Cache, Gallery, ImageViewerApp, Sizing};
use crate::ui::cache::MAX_THUMBNAIL_LOADING_SET_ITEMS;
use crate::ui::components::item_slot::thumbnail_request_limit;
use eframe::egui;
use std::ops::Range;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

// This is a last resort for stalled metadata readers. The short delay used
// to coalesce scroll updates says nothing about whether a file is measurable.
pub(super) const OPENING_TIMEOUT: Duration = Duration::from_secs(3);

pub(super) fn can_load(app: &ImageViewerApp, index: usize) -> bool {
    let path = &app.items[index].path;
    !app.cache_manager.failed_thumbnails.contains(path)
        && !app
            .file_operation_state
            .pending_deletions
            .contains_key(path)
}

impl Gallery {
    /// A row enlarged to fill the width rejected the next card at its
    /// provisional size. A narrower image can still join that visible row.
    pub(super) fn required_range(&self, sizing: Sizing, mut visible: Range<usize>) -> Range<usize> {
        if !visible.is_empty()
            && visible.end < self.rects.len()
            && self.rects[visible.end - 1].height() > sizing.target + sizing.trim.y + 0.01
            && self
                .sections
                .binary_search_by_key(&visible.end, |section| section.positions.end)
                .is_err()
        {
            visible.end += 1;
        }
        visible
    }
}

impl Cache {
    pub(super) fn frame(
        &mut self,
        ui: &egui::Ui,
        visible: Range<usize>,
        order_pending: bool,
        can_load: impl Fn(usize) -> bool,
    ) -> Poll<Arc<Gallery>> {
        let now = ui.input(|i| i.time);
        let missing = visible.clone().find(|&pos| {
            let index = self.gallery.index(pos);
            !self.viewport.painted.contains(&pos)
                && self.hints.needs_ratio(index)
                && can_load(index)
        });
        // The last sort can replace every file in the streamed prefix.
        // Give the final screen its own deadline once its order is known.
        if let Some(started) = self.opening_since {
            if order_pending && !visible.is_empty() {
                let elapsed = Duration::from_secs_f64((now - started).max(0.0));
                if elapsed < OPENING_TIMEOUT {
                    ui.ctx().request_repaint_after(OPENING_TIMEOUT - elapsed);
                    return Poll::Pending;
                }
                // Permit scrolling through a long-running sort without
                // publishing the estimated rectangles of its current page.
                self.opening_since = None;
            }
        }
        let remaining = self.viewport.wait_for(missing, now);
        if !remaining.is_zero() {
            ui.ctx().request_repaint_after(remaining);
            if self.opening_since.is_some() {
                return Poll::Pending;
            }
        }
        self.opening_since = None;
        self.retain_measured_rows(missing.filter(|_| !remaining.is_zero()));
        Poll::Ready(self.gallery.clone())
    }

    /// Start normal thumbnail work in parallel with source reads, since the
    /// file slots won't run until their rectangles can be shown and clicked.
    pub(super) fn load_visible_thumbnails(
        &self,
        app: &mut ImageViewerApp,
        visible: Range<usize>,
        moving: bool,
    ) {
        let low_res = app.uses_opengl_specific_performance_policy();
        let moving = moving
            || (low_res
                && app.last_scroll_time.elapsed()
                    < crate::app::state::THUMBNAIL_SCROLL_SETTLING_DURATION);
        let mut budget = thumbnail_request_limit(low_res, moving);
        let size = if low_res && moving {
            (129.0 / app.ui_ctx.pixels_per_point().max(1.0)).ceil() as u32
        } else {
            crate::ui::theme::MIN_GRID_THUMBNAIL_BUCKET
        };
        app.visible_group_paths.clear();
        let mut first = usize::MAX;
        let mut last = 0;
        for pos in visible {
            let index = self.gallery.index(pos);
            let item = &app.items[index];
            first = first.min(index);
            last = last.max(index);
            if self.gallery.order.is_some() {
                app.visible_group_paths.push((index, item.path.clone()));
            }
            if budget == 0
                || !self.hints.needs_early_thumbnail(index)
                || app.cache_manager.loading_set.len() >= MAX_THUMBNAIL_LOADING_SET_ITEMS
                || app.cache_manager.loading_set.contains(&item.path)
                || app.cache_manager.texture_cache.contains(&item.path)
                || app.cache_manager.pending_upload_set.contains(&item.path)
                || !can_load(app, index)
                || !crate::ui::preview_panel::ts_preview::known_media(&app.ui_ctx, item)
            {
                continue;
            }
            app.request_thumbnail_load_with_index_and_modified(
                item.path.clone(),
                size,
                pos,
                item.modified,
            );
            budget -= 1;
        }
        app.visible_index_range = (first != usize::MAX).then_some((first, last));
    }
}
