use super::*;
use egui::{pos2, vec2, Event, Modifiers, MouseWheelUnit, Rect, TouchPhase};
use std::time::Duration;

mod input;

fn wheel(unit: MouseWheelUnit, y: f32, modifiers: Modifiers) -> Event {
    Event::MouseWheel {
        unit,
        delta: vec2(0.0, y),
        phase: TouchPhase::Move,
        modifiers,
    }
}

fn notch(y: f32) -> Event {
    wheel(MouseWheelUnit::Line, y, Modifiers::NONE)
}

struct Panel {
    ctx: egui::Context,
    view: View,
    generation: usize,
    interpolate: bool,
    search: bool,
    target: f32,
    visual: f32,
    max: f32,
    last_offset: f32,
    last_scroll: Instant,
    scrolling: bool,
    reveal: Option<Range<f32>>,
    time: f64,
    dt: f64,
}

impl Panel {
    fn new(view: View) -> Self {
        let mut panel = Self {
            ctx: Default::default(),
            view,
            generation: 0,
            interpolate: true,
            search: false,
            target: 0.0,
            visual: 0.0,
            max: 4000.0,
            last_offset: 0.0,
            last_scroll: Instant::now(),
            scrolling: false,
            reveal: None,
            time: 0.0,
            dt: 1.0 / 60.0,
        };
        panel.frame(vec![Event::PointerMoved(pos2(50.0, 50.0))]);
        for _ in 0..4 {
            panel.frame(vec![]);
        }
        panel
    }

    fn frame(&mut self, events: Vec<Event>) -> Duration {
        self.time += self.dt;
        let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 400.0));
        let mut input = egui::RawInput {
            screen_rect: Some(rect),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        wheel::cancel_pending_scroll(&self.ctx, &mut input);
        let output = self.ctx.run_ui(input, |ui| {
            let mut scroll = VerticalScroll::new(
                ui,
                self.view,
                self.generation,
                self.target,
                self.interpolate,
            );
            scroll.apply_input(ui, rect, self.max, self.search);
            if let Some(item) = self.reveal.take() {
                scroll.reveal(item, rect.height(), self.max);
            }
            (self.visual, self.scrolling) = scroll.finish(
                ui,
                &mut self.target,
                &mut self.last_offset,
                &mut self.last_scroll,
            );
        });
        output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    }
}

#[test]
fn one_notch_preserves_the_original_curve_at_60_hz() {
    // Sampled from the original 220-point grid step.
    let expected = [10.52, 26.62, 45.19, 64.30, 82.82, 100.09, 115.83, 129.92];
    for (view, distance) in [(View::Grid, 220.0), (View::List, 200.0)] {
        let mut panel = Panel::new(view);
        for frame in 1..=36 {
            panel.frame(if frame == 1 {
                vec![notch(-1.0)]
            } else {
                vec![]
            });
            if let Some(&position) = expected.get(frame - 1) {
                assert!((panel.visual - position * distance / 220.0).abs() < 0.02);
            }
            if frame == 17 {
                assert!((panel.visual / distance - 0.903).abs() < 0.001);
            }
        }
        assert_eq!(panel.visual, distance);
    }
}

#[test]
fn timing_tracks_elapsed_time_and_repaints_end_with_motion() {
    for (view, distance) in [(View::Grid, 220.0), (View::List, 200.0)] {
        for fps in [30, 60, 120, 144, 240] {
            let mut panel = Panel::new(view);
            panel.dt = 1.0 / f64::from(fps);
            let start = panel.time;
            let mut delay = panel.frame(vec![notch(-1.0)]);
            assert_eq!(panel.target, distance);
            assert!(panel.visual > 0.0 && panel.visual < distance);
            while panel.visual < 0.9 * distance {
                assert!(delay.is_zero() && panel.scrolling);
                assert!(panel.time - start < 0.35);
                delay = panel.frame(vec![]);
            }
            let elapsed = panel.time - start;
            assert!((0.24..=0.35).contains(&elapsed), "{fps} FPS: {elapsed}s");
            while panel.visual != distance {
                assert!(delay.is_zero() && panel.scrolling);
                assert!(panel.time - start < 0.7);
                delay = panel.frame(vec![]);
            }
            assert!(panel.scrolling);
            let last = panel.last_scroll;
            for _ in 0..3 {
                delay = panel.frame(vec![]);
            }
            assert!(!delay.is_zero() && !panel.scrolling);
            assert_eq!(panel.last_scroll, last);
        }
    }
}

#[test]
fn prior_stalls_do_not_change_the_first_step() {
    for ms in [2.0, 16.0, 33.0, 90.0] {
        let mut panel = Panel::new(View::Grid);
        panel.ctx.request_repaint();
        assert!(panel.frame(vec![]).is_zero());
        panel.dt = ms / 1000.0;
        panel.frame(vec![notch(-1.0)]);
        assert!((panel.ctx.input(|i| i.stable_dt) * 1000.0 - ms as f32).abs() < 0.01);
        assert!((panel.visual - 10.52).abs() < 0.02);
    }
}

#[test]
fn alternating_frame_times_do_not_turn_into_a_jump_and_a_pause() {
    let mut panel = Panel::new(View::Grid);
    panel.frame(vec![notch(-1.0)]);
    for ms in [32.0, 2.0, 16.0, 17.0, 16.0] {
        let before = panel.visual;
        panel.dt = ms / 1000.0;
        panel.frame(vec![]);
        let step = panel.visual - before;
        assert!((10.0..25.0).contains(&step), "{ms}ms: {step}");
    }
    assert!((panel.visual - 100.09).abs() < 6.0);
}

#[test]
fn wheel_bursts_keep_interpolating_but_large_external_changes_jump() {
    let mut panel = Panel::new(View::Grid);
    panel.frame(vec![notch(-4.0)]);
    assert_eq!(panel.target, 880.0);
    assert!((panel.visual - 42.07).abs() < 0.02);
    panel.dt = 2.0;
    panel.frame(vec![]);
    assert!((42.0..220.0).contains(&panel.visual));
    panel.target = 2000.0;
    panel.frame(vec![]);
    assert_eq!(panel.visual, 2000.0);
}

#[test]
fn large_offsets_cannot_keep_thumbnail_work_or_repaints_active_forever() {
    for view in [View::Grid, View::List] {
        for start in [4_200_000.0, 20_000_000.0] {
            let mut panel = Panel::new(view);
            panel.max = 30_000_000.0;
            panel.target = start;
            panel.frame(vec![]);
            panel.frame(vec![notch(-1.0)]);
            assert!(panel.target > start && panel.visual < panel.target);
            for _ in 0..60 {
                panel.frame(vec![]);
            }
            assert_eq!(panel.visual, panel.target);
            assert!(!panel.frame(vec![]).is_zero());
            assert!(!panel.scrolling);
        }
    }
}

#[test]
fn shrinking_content_during_a_burst_keeps_the_visible_position_in_bounds() {
    let mut panel = Panel::new(View::List);
    panel.frame(vec![notch(-5.0)]);
    panel.max = 120.0;
    for _ in 0..45 {
        let before = panel.visual;
        panel.frame(vec![]);
        assert!((before..=panel.max).contains(&panel.visual));
    }
    assert_eq!(panel.visual, 120.0);
    panel.max = 0.0;
    panel.frame(vec![]);
    assert_eq!(panel.visual, 0.0);
}
