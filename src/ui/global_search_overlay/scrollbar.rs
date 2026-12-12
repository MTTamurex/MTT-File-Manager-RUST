use eframe::egui;

#[derive(Clone, Copy, Debug)]
struct ScrollAnimationState {
    visual_scroll_y: f32,
}

pub(super) fn compute_visual_scroll(
    ui: &egui::Ui,
    target_scroll: f32,
    viewport_h: f32,
    generation: u64,
    interpolation_enabled: bool,
) -> (f32, f32) {
    let scroll_state_id = ui.id().with("global_search_scroll_state").with(generation);
    let dt = ui.input(|i| i.predicted_dt).min(0.05);

    let visual_scroll = ui.ctx().data_mut(|d| {
        let state = d.get_temp_mut_or_insert_with::<ScrollAnimationState>(scroll_state_id, || {
            ScrollAnimationState {
                visual_scroll_y: target_scroll,
            }
        });

        if !interpolation_enabled {
            state.visual_scroll_y = target_scroll;
        } else {
            let t = (dt * 9.0).min(1.0);

            if (state.visual_scroll_y - target_scroll).abs() > viewport_h * 1.5 {
                state.visual_scroll_y = target_scroll;
            } else {
                state.visual_scroll_y =
                    state.visual_scroll_y + (target_scroll - state.visual_scroll_y) * t;
            }

            if (state.visual_scroll_y - target_scroll).abs() < 1.0 {
                state.visual_scroll_y = target_scroll;
            }
        }

        state.visual_scroll_y
    });

    let scroll_delta = (visual_scroll - target_scroll).abs();
    if scroll_delta > 0.5 {
        ui.ctx().request_repaint();
    }

    (visual_scroll, scroll_delta)
}

pub(super) fn set_visual_scroll(ui: &egui::Ui, target_scroll: f32, generation: u64) {
    let scroll_state_id = ui.id().with("global_search_scroll_state").with(generation);
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            scroll_state_id,
            ScrollAnimationState {
                visual_scroll_y: target_scroll,
            },
        );
    });
}
