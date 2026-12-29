//! Wheel events shared by the file views and settings.
use eframe::egui;

fn cancel_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::new(("wheel_cancel", viewport))
}

pub(crate) fn request_scroll_cancel(ctx: &egui::Context) {
    let id = cancel_id(ctx.viewport_id());
    ctx.data_mut(|data| data.insert_temp(id, ()));
}

/// Clear egui's unprocessed wheel motion before it can be combined with
/// fresh input. The cancellation belongs to the window that took the gesture.
pub(crate) fn cancel_pending_scroll(ctx: &egui::Context, input: &mut egui::RawInput) {
    let id = cancel_id(input.viewport_id);
    if ctx.data_mut(|data| data.remove_temp::<()>(id)).is_some() {
        input.events.insert(
            0,
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Cancel,
                delta: egui::Vec2::ZERO,
                modifiers: egui::Modifiers::NONE,
            },
        );
    }
}

#[derive(Default)]
struct WheelInput {
    delta: egui::Vec2,
    other_gesture: bool,
}

/// Match egui's native units and modifier routing. Shortcuts and overlays
/// remove consumed events from `events` before the views are rendered.
fn wheel_input(input: &egui::InputState, viewport_height: f32) -> WheelInput {
    const LINE_SCROLL_SPEED: f32 = 40.0;
    let mut wheel = WheelInput::default();
    for event in &input.events {
        let egui::Event::MouseWheel {
            unit,
            delta,
            phase: egui::TouchPhase::Move,
            modifiers,
        } = event
        else {
            continue;
        };
        if modifiers.matches_any(egui::Modifiers::COMMAND) {
            wheel.other_gesture = true;
            continue;
        }
        let mut delta = match unit {
            egui::MouseWheelUnit::Point => *delta,
            egui::MouseWheelUnit::Line => *delta * LINE_SCROLL_SPEED,
            egui::MouseWheelUnit::Page => *delta * viewport_height,
        };
        let horizontal = modifiers.matches_any(egui::Modifiers::SHIFT);
        let vertical = modifiers.matches_any(egui::Modifiers::ALT);
        if horizontal && !vertical {
            delta = egui::vec2(delta.x + delta.y, 0.0);
        } else if !horizontal && vertical {
            delta = egui::vec2(0.0, delta.x + delta.y);
        }
        wheel.other_gesture |= delta.x != 0.0;
        wheel.delta += delta;
    }
    wheel
}

pub fn raw_wheel_delta(input: &egui::InputState, viewport_height: f32) -> egui::Vec2 {
    wheel_input(input, viewport_height).delta
}

#[derive(Default)]
pub(super) struct VerticalDelta {
    pub points: f32,
    pub smooth: bool,
}

/// Claim only fresh vertical input. A viewport-wide Cancel would also
/// interrupt horizontal scrolling or zoom, so leave mixed gestures alone.
pub(super) fn vertical_delta(ui: &egui::Ui, height: f32) -> VerticalDelta {
    let (delta, cancel) = ui.input_mut(|input| {
        let wheel = wheel_input(input, height);
        let points = wheel.delta.y;
        // egui retains modifiers for the duration of a touch gesture, even
        // if Shift or Ctrl was released. Respect its axis and prior consumers.
        if points == 0.0 || input.smooth_scroll_delta.y == 0.0 {
            return (VerticalDelta::default(), false);
        }
        // egui passes through touchpad motion and small Point events, but
        // smooths large Point events, lines and pages over several frames.
        let smooth = input.smooth_scroll_delta.y != points;
        let cancel = smooth && !wheel.other_gesture && input.smooth_scroll_delta.x == 0.0;
        input.smooth_scroll_delta.y = 0.0;
        (VerticalDelta { points, smooth }, cancel)
    });
    if cancel {
        request_scroll_cancel(ui.ctx());
    }
    delta
}
