use eframe::egui::Ui;

const GRID_SCROLL_SPEED: f32 = 5.5;
const OPENGL_SCROLL_RESPONSE_RATE: f32 = 9.751_135;
const MAX_SCROLL_FRAME_DT: f32 = 0.05;
const SNAP_DISTANCE_IN_VIEWPORTS: f32 = 1.5;

#[derive(Clone, Copy, Debug)]
struct ScrollState {
    visual_scroll_y: f32,
}

/// During smooth scrolling the rows still on screen may be far from the
/// destination. A large jump snaps straight to the destination instead.
pub(super) fn previous_visual_scroll(
    ui: &Ui,
    generation: usize,
    target: f32,
    viewport: f32,
    interpolate: bool,
) -> f32 {
    if !interpolate {
        return target;
    }
    let id = ui.id().with("scroll_state").with(generation);
    ui.data(|data| data.get_temp::<ScrollState>(id))
        .map(|state| state.visual_scroll_y)
        .filter(|&y| (y - target).abs() <= viewport * SNAP_DISTANCE_IN_VIEWPORTS)
        .unwrap_or(target)
}

/// Reflow above the viewport moves both ends of the interpolation equally.
pub(super) fn shift_visual_scroll(ui: &Ui, generation: usize, shift: f32) {
    let id = ui.id().with("scroll_state").with(generation);
    ui.data_mut(|data| {
        if let Some(mut state) = data.get_temp::<ScrollState>(id) {
            state.visual_scroll_y += shift;
            data.insert_temp(id, state);
        }
    });
}

fn scroll_interpolation_factor(dt: f32, use_elapsed_time: bool) -> f32 {
    let dt = dt.clamp(0.0, MAX_SCROLL_FRAME_DT);
    if use_elapsed_time {
        1.0 - (-OPENGL_SCROLL_RESPONSE_RATE * dt).exp()
    } else {
        (dt * 9.0).min(1.0)
    }
}

pub(super) fn apply_scroll_input(
    ui: &Ui,
    target_scroll: &mut f32,
    max_scroll: f32,
    global_search_active: bool,
    interpolation_enabled: bool,
) {
    let viewport = ui.available_rect_before_wrap();
    let consume_scroll = !global_search_active
        && ui.ctx().pointer_hover_pos().is_some_and(|pos| {
            viewport.contains(pos)
                && ui
                    .ctx()
                    .layer_id_at(pos)
                    .is_none_or(|layer| layer.order == eframe::egui::Order::Background)
        });
    let scroll_delta = if consume_scroll {
        ui.input(|i| {
            if interpolation_enabled {
                i.smooth_scroll_delta.y
            } else {
                crate::ui::views::common::raw_wheel_delta(i, viewport.height()).y
            }
        })
    } else {
        0.0
    };

    if scroll_delta != 0.0 {
        *target_scroll += -scroll_delta * GRID_SCROLL_SPEED;
    }

    *target_scroll = target_scroll.clamp(0.0, max_scroll);
}

pub(super) fn compute_visual_scroll(
    ui: &Ui,
    target_scroll: f32,
    viewport_h: f32,
    max_scroll: f32,
    generation: usize,
    use_opengl_performance_policy: bool,
    interpolation_enabled: bool,
) -> (f32, f32) {
    // Scope scroll state to folder generation so visual_scroll resets on navigation
    let scroll_state_id = ui.id().with("scroll_state").with(generation);
    // Use predicted_dt (fixed, ~16.67ms) instead of stable_dt (variable).
    // stable_dt inherits latency spikes from eframe/wgpu (tessellation+present),
    // causing the lerp to "jump" on slow frames and "snap back" on following frames.
    // predicted_dt is constant and guarantees uniform visual motion.
    let dt = ui.input(|i| {
        if use_opengl_performance_policy {
            i.stable_dt
        } else {
            i.predicted_dt
        }
    });

    let visual_scroll = ui.ctx().data_mut(|d| {
        let state = d.get_temp_mut_or_insert_with::<ScrollState>(scroll_state_id, || ScrollState {
            visual_scroll_y: target_scroll,
        });
        state.visual_scroll_y = state.visual_scroll_y.clamp(0.0, max_scroll);

        if !interpolation_enabled {
            state.visual_scroll_y = target_scroll;
        } else {
            let t = scroll_interpolation_factor(dt, use_opengl_performance_policy);

            if (state.visual_scroll_y - target_scroll).abs()
                > viewport_h * SNAP_DISTANCE_IN_VIEWPORTS
            {
                state.visual_scroll_y = target_scroll;
            } else {
                state.visual_scroll_y =
                    state.visual_scroll_y + (target_scroll - state.visual_scroll_y) * t;
            }

            if (state.visual_scroll_y - target_scroll).abs() < 1.0 {
                state.visual_scroll_y = target_scroll;
            }
        }
        state.visual_scroll_y = state.visual_scroll_y.clamp(0.0, max_scroll);

        state.visual_scroll_y
    });

    let scroll_delta = (visual_scroll - target_scroll).abs();
    if scroll_delta > 0.5 {
        // FIX: request_repaint() (immediate) instead of request_repaint_after(16ms).
        //
        // The 16ms timer is not synchronized with wgpu/driver vsync. When
        // the timer fires in the middle of a vsync cycle (e.g. 3ms before the next
        // present), eframe schedules update() too late -> it misses the
        // vsync window -> present() waits one more cycle (~16.7ms extra) -> effective dt
        // of ~33-42ms instead of ~16.7ms. This happens about every ~1 second,
        // creating the rhythmic micro-stutter pattern observed in the logs.
        //
        // request_repaint() asks for "as early as possible", and eframe synchronizes
        // naturally with vsync, eliminating the timing conflict.
        ui.ctx().request_repaint();
    }

    (visual_scroll, scroll_delta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    #[test]
    fn gallery_tracks_visible_rows_during_interpolation_and_snaps_for_large_jumps() {
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            let (y, _) = compute_visual_scroll(ui, 200.0, 300.0, 4000.0, 1, false, true);
            assert_eq!(previous_visual_scroll(ui, 1, 320.0, 300.0, true), y);
            assert_eq!(previous_visual_scroll(ui, 1, 320.0, 300.0, false), 320.0);
            assert_eq!(previous_visual_scroll(ui, 1, 3000.0, 300.0, true), 3000.0);
            assert_eq!(previous_visual_scroll(ui, 2, 320.0, 300.0, true), 320.0);
            shift_visual_scroll(ui, 1, -50.0);
            assert_eq!(previous_visual_scroll(ui, 1, 270.0, 300.0, true), y - 50.0);
        });
    }

    #[test]
    fn opengl_interpolation_preserves_60_hz_response() {
        assert!((scroll_interpolation_factor(1.0 / 60.0, true) - 0.15).abs() < 0.000_01);
    }

    #[test]
    fn opengl_interpolation_depends_on_elapsed_time_not_frame_count() {
        let one_frame_remaining = 1.0 - scroll_interpolation_factor(1.0 / 30.0, true);
        let half_frame_remaining = 1.0 - scroll_interpolation_factor(1.0 / 60.0, true);
        assert!((one_frame_remaining - half_frame_remaining.powi(2)).abs() < 0.000_01);
    }

    #[test]
    fn non_opengl_interpolation_keeps_existing_linear_step() {
        assert!((scroll_interpolation_factor(1.0 / 60.0, false) - 0.15).abs() < f32::EPSILON);
    }
}
