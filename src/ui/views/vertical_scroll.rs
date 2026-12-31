//! Vertical motion for virtualized file views. Gallery measurement can run
//! between applying the wheel and revealing the keyboard selection.
use super::common::track_thumbnail_scroll;
use crate::ui::wheel;
use eframe::egui;
use std::ops::Range;
use std::time::Instant;

const JUMP_VIEWPORTS: f32 = 1.5;
const MAX_FRAME_DT: f32 = 1.0 / 30.0;

#[derive(Clone, Copy, Debug, Hash)]
pub(crate) enum View {
    Grid,
    List,
}

#[derive(Clone, Copy)]
struct Motion {
    generation: usize,
    frame: u64,
    visual: f32,
    target: f32,
    // Travel still being released by the wheel's acceleration curve.
    pending: f32,
    frame_dt: f32,
}

pub(crate) struct VerticalScroll {
    id: egui::Id,
    speed: f32,
    interpolate: bool,
    fresh: bool,
    external: bool,
    motion: Motion,
}

impl VerticalScroll {
    pub(crate) fn new(
        ui: &egui::Ui,
        view: View,
        generation: usize,
        target: f32,
        interpolate: bool,
    ) -> Self {
        // One slot per physical panel and view. Returning to a hidden view
        // or changing folders starts at the restored position.
        let id = ui.id().with(("vertical_scroll", view));
        let frame = ui.ctx().cumulative_frame_nr();
        let previous = ui
            .data(|d| d.get_temp::<Motion>(id))
            .filter(|m| m.generation == generation && frame.saturating_sub(m.frame) <= 1);
        let mut motion = previous.unwrap_or(Motion {
            generation,
            frame,
            visual: target,
            target,
            pending: 0.0,
            frame_dt: 0.0,
        });
        let external = motion.target != target;
        motion.target = target;
        motion.frame = frame;
        Self {
            id,
            speed: match view {
                View::Grid => 5.5,
                View::List => 5.0,
            },
            interpolate,
            fresh: previous.is_none(),
            external,
            motion,
        }
    }

    pub(super) fn target(&self) -> f32 {
        self.motion.target
    }

    pub(super) fn visual(&self) -> f32 {
        self.motion.visual
    }

    pub(super) fn apply_input(
        &mut self,
        ui: &egui::Ui,
        viewport: egui::Rect,
        max_scroll: f32,
        global_search_active: bool,
    ) {
        let hovered = !global_search_active
            && ui.is_enabled()
            && ui.ctx().pointer_hover_pos().is_some_and(|pos| {
                viewport.contains(pos)
                    && ui.clip_rect().contains(pos)
                    && ui
                        .ctx()
                        .layer_id_at(pos)
                        .is_none_or(|layer| layer.order == egui::Order::Background)
            });
        let wheel = if hovered {
            wheel::vertical_delta(ui, viewport.height())
        } else {
            wheel::VerticalDelta::default()
        };
        let delta = -wheel.points * self.speed;
        let m = &mut self.motion;
        m.constrain(max_scroll);
        if !self.interpolate {
            m.target = (m.target + delta).clamp(0.0, max_scroll);
            return;
        }
        // The scrollbar or selection autoscroll can write an offset after
        // painting. A simultaneous wheel event starts at that new position.
        if self.external {
            m.pending = 0.0;
            if delta != 0.0 || (m.target - m.visual).abs() > viewport.height() * JUMP_VIEWPORTS {
                m.settle();
            }
        }
        if delta != 0.0 {
            self.fresh = false;
            if (m.target - m.visual) * delta < 0.0 {
                m.target = m.visual;
                m.pending = 0.0;
            }
            let before = m.target;
            m.target = (before + delta).clamp(0.0, max_scroll);
            if wheel.smooth {
                m.pending += m.target - before;
            }
        }
    }

    pub(super) fn reveal(&mut self, item: Range<f32>, height: f32, max_scroll: f32) {
        let m = &mut self.motion;
        let target = if item.start < m.target {
            item.start
        } else if item.end > m.target + height {
            item.end - height
        } else {
            return;
        };
        m.target = target.clamp(0.0, max_scroll);
        m.pending = 0.0;
        if self.fresh || (m.target - m.visual).abs() > height * JUMP_VIEWPORTS {
            m.settle();
        }
    }

    /// Restoring a listing invalidates the previous screen's animation. Measure
    /// the selected row at its destination even for a short scroll.
    pub(super) fn reveal_now(&mut self, item: Range<f32>, height: f32, max_scroll: f32) {
        self.reveal(item, height, max_scroll);
        self.motion.settle();
    }

    /// Reflow above the viewport moves both ends of the animation equally.
    pub(super) fn shift(&mut self, shift: f32, max_scroll: f32) {
        self.motion.target += shift;
        self.motion.visual += shift;
        self.motion.constrain(max_scroll);
    }

    /// For a long wheel burst measure the rows about to be painted, without
    /// walking the entire distance to the destination or advancing twice.
    pub(super) fn measurement_range(&self, ui: &egui::Ui, height: f32) -> (f32, Range<f32>) {
        let m = self.motion;
        if !self.interpolate {
            (m.target, m.target..m.target + height)
        } else if (m.visual - m.target).abs() > height * JUMP_VIEWPORTS {
            let mut next = m;
            next.advance(ui, self.speed);
            (next.visual, next.visual..next.visual + height)
        } else {
            (
                m.visual,
                m.visual.min(m.target)..m.visual.max(m.target) + height,
            )
        }
    }

    pub(super) fn finish(
        &mut self,
        ui: &egui::Ui,
        target: &mut f32,
        last_offset: &mut f32,
        last_scroll_time: &mut Instant,
    ) -> (f32, bool) {
        let m = &mut self.motion;
        let gap = (m.target - m.visual).abs();
        if self.interpolate {
            m.advance(ui, self.speed);
        } else {
            m.settle();
        }
        ui.data_mut(|d| *d.get_temp_mut_or(self.id, *m) = *m);
        *target = m.target;
        if m.visual != m.target {
            ui.ctx().request_repaint();
        }
        // Include the final step and direct (non-interpolated) changes in
        // thumbnail throttling. Only unfinished motion needs another frame.
        let scrolling = track_thumbnail_scroll(m.target, gap, last_offset, last_scroll_time);
        (m.visual, scrolling)
    }
}

impl Motion {
    fn constrain(&mut self, max_scroll: f32) {
        self.visual = self.visual.clamp(0.0, max_scroll);
        self.target = self.target.clamp(0.0, max_scroll);
        let gap = self.target - self.visual;
        self.pending = self.pending.clamp(gap.min(0.0), gap.max(0.0));
    }

    fn settle(&mut self) {
        self.visual = self.target;
        self.pending = 0.0;
        self.frame_dt = 0.0;
    }

    fn advance(&mut self, ui: &egui::Ui, speed: f32) {
        if self.visual == self.target {
            self.settle();
            return;
        }
        let (elapsed, predicted) = ui.input(|i| (i.stable_dt, i.predicted_dt));
        // The interval before a new gesture belongs to the previous paint.
        // Filter alternating long and short presentation intervals thereafter.
        if self.frame_dt == 0.0 {
            self.frame_dt = predicted.min(MAX_FRAME_DT);
        } else if elapsed > 0.0 {
            self.frame_dt += (elapsed.min(MAX_FRAME_DT) - self.frame_dt) / 3.0;
        } else {
            return;
        }
        // Match egui's discrete wheel ramp (90% in 100 ms) and the original
        // visual response (15% of the gap per frame at 60 Hz).
        if self.pending.abs() < speed {
            self.pending = 0.0;
        } else {
            self.pending -=
                self.pending * egui::emath::exponential_smooth_factor(0.90, 0.1, self.frame_dt);
        }
        let factor = 1.0 - 0.85_f32.powf(self.frame_dt * 60.0);
        let next = self.visual + (self.target - self.pending - self.visual) * factor;
        // At large offsets a remaining step can round back to the same f32.
        if (self.target - next).abs() < 1.0 || (next == self.visual && self.pending == 0.0) {
            self.settle();
        } else {
            self.visual = next;
        }
    }
}

#[cfg(test)]
mod tests;
