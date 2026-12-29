use super::*;

#[test]
fn direction_change_discards_remaining_motion() {
    let mut panel = Panel::new(View::Grid);
    panel.frame(vec![notch(-2.0)]);
    let before = panel.visual;
    assert!(before > 0.0 && before < 220.0);
    panel.frame(vec![notch(1.0)]);
    assert_eq!(panel.target, 0.0);
    assert!(panel.visual < before);
}

#[test]
fn wheel_after_a_scrollbar_change_uses_the_new_target() {
    let mut panel = Panel::new(View::List);
    panel.frame(vec![notch(-1.0)]);
    panel.target = 800.0;
    panel.frame(vec![notch(1.0)]);
    assert_eq!(panel.target, 600.0);
    assert!((600.0..800.0).contains(&panel.visual));
    panel.target = 300.0;
    panel.frame(vec![wheel(MouseWheelUnit::Point, -4.0, Modifiers::NONE)]);
    assert_eq!(panel.target, 320.0);
    assert!((panel.visual - 303.0).abs() < 0.01);
}

#[test]
fn moving_the_pointer_does_not_transfer_motion_between_panels() {
    let ctx = egui::Context::default();
    let mut targets = [0.0; 2];
    let mut offsets = [0.0; 2];
    let mut last = [Instant::now(); 2];
    let mut frame = |x, event| {
        let mut input = egui::RawInput {
            events: vec![Event::PointerMoved(pos2(x, 50.0))],
            ..Default::default()
        };
        input.events.extend(event);
        wheel::cancel_pending_scroll(&ctx, &mut input);
        let mut positions = [0.0; 2];
        let _ = ctx.run_ui(input, |ui| {
            for i in 0..2 {
                let rect = Rect::from_min_size(pos2(i as f32 * 300.0, 0.0), vec2(300.0, 400.0));
                let child =
                    ui.new_child(egui::UiBuilder::new().id(egui::Id::new(i)).max_rect(rect));
                let mut scroll = VerticalScroll::new(&child, View::Grid, 1, targets[i], true);
                scroll.apply_input(&child, rect, 4000.0, false);
                positions[i] = scroll
                    .finish(&child, &mut targets[i], &mut offsets[i], &mut last[i])
                    .0;
            }
        });
        positions
    };
    let first = frame(50.0, Some(notch(-1.0)));
    assert!(first[0] > 0.0);
    assert_eq!(first[1], 0.0);
    let second = frame(350.0, None);
    assert!(second[0] > first[0]);
    assert_eq!(second[1], 0.0);
    let third = frame(350.0, Some(notch(-2.0)));
    assert!(third[0] > second[0] && third[1] > 0.0);
    for _ in 0..44 {
        frame(350.0, None);
    }
    assert_eq!(frame(350.0, None), [220.0, 440.0]);
}

#[test]
fn direct_or_clamped_input_ends_egui_smoothing_and_tracks_only_real_travel() {
    for (interpolate, max) in [(false, 4000.0), (true, 0.0)] {
        let mut panel = Panel::new(View::List);
        panel.interpolate = interpolate;
        panel.max = max;
        panel.frame(vec![notch(-1.0)]);
        assert_eq!(panel.visual, 200.0_f32.min(max));
        assert_eq!(panel.scrolling, max > 0.0);
        let last_scroll = panel.last_scroll;
        for _ in 0..2 {
            panel.frame(vec![]);
            assert_eq!(panel.ctx.input(|i| i.smooth_scroll_delta.y), 0.0);
        }
        assert!(!panel.frame(vec![]).is_zero());
        assert_eq!(panel.last_scroll, last_scroll);
    }
}

#[test]
fn fractional_wheel_steps_and_toggling_interpolation_preserve_the_destination() {
    let mut panel = Panel::new(View::Grid);
    panel.frame(vec![notch(-0.5), notch(-0.5)]);
    assert_eq!(panel.target, 220.0);
    assert!((panel.visual - 10.52).abs() < 0.02);
    panel.frame(vec![notch(-0.25)]);
    assert_eq!(panel.target, 275.0);
    assert!((panel.visual - 29.25).abs() < 0.02);
    panel.interpolate = false;
    panel.frame(vec![notch(-0.5)]);
    assert_eq!(panel.visual, 385.0);
    panel.interpolate = true;
    panel.frame(vec![]);
    assert_eq!(panel.visual, 385.0);
}

#[test]
fn touchpad_motion_and_large_discrete_point_steps_follow_egui_routing() {
    let mut panel = Panel::new(View::Grid);
    let points = wheel(MouseWheelUnit::Point, -40.0, Modifiers::NONE);
    panel.frame(vec![points.clone()]);
    assert!((panel.visual - 10.52).abs() < 0.02);
    let mut panel = Panel::new(View::Grid);
    panel.frame(vec![Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: egui::Vec2::ZERO,
        phase: TouchPhase::Start,
        modifiers: Modifiers::NONE,
    }]);
    panel.frame(vec![points]);
    assert_eq!(panel.target, 220.0);
    assert!((panel.visual - 33.0).abs() < 0.01);
}

#[test]
fn shortcuts_search_and_horizontal_input_do_not_scroll_files() {
    let mut panel = Panel::new(View::List);
    panel.frame(vec![wheel(MouseWheelUnit::Line, -1.0, Modifiers::CTRL)]);
    panel.search = true;
    panel.frame(vec![notch(-1.0)]);
    panel.search = false;
    panel.frame(vec![]);
    assert_eq!(panel.visual, 0.0);
    panel.frame(vec![wheel(MouseWheelUnit::Line, -1.0, Modifiers::SHIFT)]);
    panel.frame(vec![]);
    assert!(panel.ctx.input(|i| i.smooth_scroll_delta.x < 0.0));
    assert_eq!(panel.target, 0.0);
}

#[test]
fn releasing_shift_during_a_horizontal_touch_gesture_does_not_add_vertical_motion() {
    let mut panel = Panel::new(View::List);
    panel.frame(vec![Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: egui::Vec2::ZERO,
        phase: TouchPhase::Start,
        modifiers: Modifiers::SHIFT,
    }]);
    panel.frame(vec![wheel(MouseWheelUnit::Point, -10.0, Modifiers::NONE)]);
    assert_eq!(panel.ctx.input(|i| i.smooth_scroll_delta.x), -10.0);
    assert_eq!(panel.target, 0.0);
}

#[test]
fn disabling_interpolation_tracks_the_final_move_and_leaves_no_pending_motion() {
    let mut panel = Panel::new(View::Grid);
    panel.frame(vec![notch(-1.0)]);
    panel.interpolate = false;
    panel.frame(vec![]);
    assert_eq!(panel.visual, 220.0);
    assert!(panel.scrolling);
    panel.interpolate = true;
    panel.frame(vec![]);
    assert_eq!(panel.visual, 220.0);
    assert!(!panel.scrolling);
}

#[test]
fn navigation_resets_motion_and_reveals_the_selected_row() {
    let mut panel = Panel::new(View::List);
    panel.frame(vec![notch(-1.0)]);
    panel.generation += 1;
    panel.target = 0.0;
    panel.reveal = Some(500.0..520.0);
    panel.frame(vec![]);
    assert_eq!(panel.visual, 120.0);
    panel.reveal = Some(20.0..40.0);
    panel.frame(vec![]);
    assert_eq!(panel.target, 20.0);
    panel.interpolate = false;
    panel.frame(vec![]);
    assert_eq!(panel.visual, 20.0);
}

#[test]
fn a_hidden_view_does_not_resume_an_old_animation() {
    let mut panel = Panel::new(View::Grid);
    panel.frame(vec![notch(-1.0)]);
    panel.view = View::List;
    panel.frame(vec![]);
    assert_eq!(panel.visual, 220.0);
    panel.view = View::Grid;
    panel.frame(vec![]);
    assert_eq!(panel.visual, 220.0);
    assert!(!panel.scrolling);
}
