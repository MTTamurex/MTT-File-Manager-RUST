//! Keep learning aspect ratios during a scroll, but publish a single layout
//! for a burst of disk hints, decoded thumbnails and texture uploads.
use super::{Cache, Sizing};
use crate::app::state::THUMBNAIL_SCROLL_SETTLING_DURATION;
use eframe::egui;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

const QUIET_TIME: Duration = Duration::from_millis(120);

#[derive(Clone, Default)]
pub(super) struct Pending {
    positions: Range<usize>,
    changed_at: Option<f64>,
}

impl Pending {
    fn include(&mut self, positions: Range<usize>) {
        if positions.is_empty() {
            return;
        }
        if self.positions.is_empty() {
            self.positions = positions;
        } else {
            self.positions.start = self.positions.start.min(positions.start);
            self.positions.end = self.positions.end.max(positions.end);
        }
        self.changed_at = None;
    }

    pub(super) fn ready(
        &mut self,
        ui: &egui::Ui,
        immediate: bool,
        moving: bool,
        visible_loads: impl FnOnce() -> bool,
    ) -> bool {
        if self.positions.is_empty() {
            return false;
        }
        if immediate {
            return true;
        }
        let now = ui.input(|input| input.time);
        let changed = *self.changed_at.get_or_insert(now);
        let elapsed = Duration::from_secs_f64((now - changed).max(0.0));
        // Wait a little longer for outstanding visible thumbnails, but never
        // let a stalled worker indefinitely hold up the rest of the viewport.
        let delay = if moving {
            QUIET_TIME
        } else if elapsed < QUIET_TIME {
            QUIET_TIME - elapsed
        } else if elapsed < THUMBNAIL_SCROLL_SETTLING_DURATION && visible_loads() {
            THUMBNAIL_SCROLL_SETTLING_DURATION - elapsed
        } else {
            return true;
        };
        // A direct wheel step or the last animation frame may have no successor.
        ui.ctx().request_repaint_after(delay);
        false
    }
}

impl Cache {
    /// Prepare upcoming rows before they enter the viewport. The first
    /// excluded card can still change where the last visible row breaks.
    pub(super) fn changes_below(&self, bottom: f32) -> bool {
        self.pending
            .positions
            .start
            .checked_sub(1)
            .is_some_and(|previous| self.gallery.rects[previous].top() >= bottom)
    }

    pub(super) fn measure(
        &mut self,
        sizing: Sizing,
        scroll: f32,
        viewport: f32,
        mut lookup: impl FnMut(usize) -> Option<f32>,
    ) {
        let margin = sizing.margin(viewport);
        let positions = self
            .gallery
            .visible(scroll - margin, scroll + viewport + margin);
        let mut changed = positions.end..positions.end;
        for pos in positions {
            let index = self.gallery.index(pos);
            let Some(ratio) = self.hints.resolve(index, lookup(index)) else {
                continue;
            };
            // A bucket upgrade can round either dimension by one pixel.
            if (self.ratios[index] - ratio).abs() > 0.005 * ratio {
                self.ratios[index] = ratio;
                changed.start = changed.start.min(pos);
                changed.end = pos + 1;
            }
        }
        self.pending.include(changed);
    }

    pub(super) fn apply_measurements(&mut self, sizing: Sizing) -> bool {
        let changed = std::mem::take(&mut self.pending).positions;
        if changed.is_empty() {
            return false;
        }
        Arc::make_mut(&mut self.gallery).reflow(sizing, &self.ratios, changed);
        true
    }
}
