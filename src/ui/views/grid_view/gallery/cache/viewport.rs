//! Keep scrolling live while rows outside the previous screen are measured.
use super::{opening, Anchor, Cache, ImageViewerApp, Sizing};
use eframe::egui;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Default)]
pub(super) struct Viewport {
    pub(super) visible: Range<usize>,
    pub(super) painted: Range<usize>,
    anchor: Option<usize>,
    waiting: Option<(usize, f64)>,
}

impl Cache {
    /// Measuring a row above the viewport can put an earlier file on the
    /// anchor's row. Picking the new leftmost file after every result would
    /// walk backwards through the listing even when scrolling has stopped.
    pub(super) fn measurement_anchor(
        &mut self,
        scroll: f32,
        height: f32,
        focus: Option<usize>,
    ) -> Option<Anchor> {
        let anchor = Anchor::capture(&self.gallery, scroll, height, focus);
        let Some(Anchor::Item { position, offset }) = anchor else {
            self.viewport.anchor = None;
            return anchor;
        };
        let rects = &self.gallery.rects;
        let position = self
            .viewport
            .anchor
            .filter(|&previous| rects[previous].top() == rects[position].top())
            .unwrap_or(position);
        self.viewport.anchor = Some(position);
        Some(Anchor::Item { position, offset })
    }

    pub(super) fn request_viewport(
        &mut self,
        ui: &egui::Ui,
        app: &ImageViewerApp,
        sizing: Sizing,
        bounds: Range<f32>,
        order_pending: bool,
    ) -> Range<usize> {
        let gallery = &self.gallery;
        let visible = gallery.visible(bounds.start, bounds.end);
        let needed = gallery.required_range(sizing, visible.clone());
        let margin = sizing.margin(bounds.end - bounds.start);
        let near = gallery.visible(bounds.start - margin, bounds.end + margin);
        self.viewport.visible = visible;
        for pos in needed.clone() {
            let index = gallery.index(pos);
            self.hints
                .observe_visible(ui.ctx(), &app.items[index], index);
        }

        // A seek can land in the middle of an entirely unmeasured listing.
        // Request this screen first, then its immediate neighbours. Do not
        // wait for anything outside the viewport or scan the distance travelled.
        let above = near.start..needed.start;
        let indices = needed
            .clone()
            .chain(above.rev())
            .chain(needed.end..near.end)
            .map(|pos| gallery.index(pos));
        self.hints.request(
            ui.ctx(),
            &app.items,
            &app.thumbnail_request_epochs,
            &app.disk_cache,
            indices.clone(),
        );
        if !order_pending || self.opening_since.is_none() {
            self.hints.request_originals(
                ui.ctx(),
                &app.columns.media,
                &app.items,
                &app.thumbnail_request_epochs,
                indices.filter(|&index| opening::can_load(app, index)),
            );
        }
        needed
    }

    pub(super) fn retain_measured_rows(&mut self, missing: Option<usize>) {
        let viewport = &mut self.viewport;
        let retained = if let Some(pos) = missing {
            // As the wheel moves down, extend the painted area one complete
            // row at a time. After a jump there is no previous row to keep.
            if viewport.painted.contains(&viewport.visible.start) && pos > viewport.painted.end {
                let rects = &self.gallery.rects;
                let mut end = rects.partition_point(|r| r.top() < rects[pos].top());
                if let Some(sizing) = self.sizing {
                    let rows = viewport.visible.start..end;
                    if self.gallery.required_range(sizing, rows).end > end {
                        end = rects.partition_point(|r| r.top() < rects[end - 1].top());
                    }
                }
                viewport.painted.end = viewport.painted.end.max(end);
            } else if viewport.visible.contains(&viewport.painted.start)
                && pos < viewport.painted.start
            {
                // When scrolling up, the last unresolved file above the
                // previous screen determines the first complete row.
                let last = (pos..viewport.painted.start)
                    .rfind(|&i| self.hints.needs_ratio(self.gallery.index(i)))
                    .unwrap_or(pos);
                let rects = &self.gallery.rects;
                viewport.painted.start = rects
                    .partition_point(|r| r.top() <= rects[last].top())
                    .min(viewport.painted.start);
            }
            Some(viewport.painted.clone())
        } else {
            viewport.painted = viewport.visible.clone();
            None
        };
        if self.gallery.retained_rows != retained {
            Arc::make_mut(&mut self.gallery).retained_rows = retained;
        }
    }
}

impl Viewport {
    // A long scroll or a slow sequence of successful reads must not use up
    // the timeout of a file that has only just entered the viewport.
    pub(super) fn wait_for(&mut self, pos: Option<usize>, now: f64) -> Duration {
        let Some(pos) = pos else {
            self.waiting = None;
            return Duration::ZERO;
        };
        let (previous, since) = self.waiting.get_or_insert((pos, now));
        if *previous != pos {
            *previous = pos;
            *since = now;
        }
        opening::OPENING_TIMEOUT.saturating_sub(Duration::from_secs_f64((now - *since).max(0.0)))
    }
}
