//! Intermediate snapshots are disposable. Always deliver the completed job.
use crossbeam_channel::Sender;
use eframe::egui;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

pub(super) fn media_input_active(ctx: &egui::Context, since_scroll: Duration) -> bool {
    // Publication precedes click and wheel handling. Cover the release frame
    // and the first scroll event, including independent Miller scroll areas.
    let (held, moving) = ctx.input(|input| {
        (
            input.pointer.any_down(),
            input.pointer.any_released() || input.smooth_scroll_delta != egui::Vec2::ZERO,
        )
    });
    if moving {
        ctx.request_repaint();
        return true;
    }
    if let Some(delay) =
        crate::app::state::THUMBNAIL_SCROLL_SETTLING_DURATION.checked_sub(since_scroll)
    {
        ctx.request_repaint_after(delay);
        return true;
    }
    held
}

pub(super) struct Update<T> {
    pub signature: u64,
    pub cancelled: Arc<AtomicBool>,
    pub value: T,
}

pub(super) fn publish<T: Default>(
    sender: &Sender<Update<T>>,
    signature: u64,
    cancelled: &Arc<AtomicBool>,
    ctx: &egui::Context,
    run: impl FnOnce(&mut dyn FnMut(T)) -> Option<T>,
) -> bool {
    if cancelled.load(Ordering::Acquire) {
        return true;
    }
    let update = |value| Update {
        signature,
        cancelled: cancelled.clone(),
        value,
    };
    let result = run(&mut |value| {
        // Reserve room for the final result, including when a Miller parent
        // cannot update during a long drag.
        let room = sender
            .capacity()
            .is_none_or(|limit| sender.len() < limit.div_ceil(2));
        if room && !cancelled.load(Ordering::Acquire) && sender.try_send(update(value)).is_ok() {
            ctx.request_repaint();
        }
    });
    if !cancelled.load(Ordering::Acquire) {
        if sender.send(update(result.unwrap_or_default())).is_err() {
            return false;
        }
        ctx.request_repaint();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::bounded;

    #[test]
    fn media_updates_wait_through_pointer_release_and_scroll_settling() {
        let ctx = egui::Context::default();
        let idle = Duration::from_secs(2);
        let button = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(12.0, 20.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let frame = |events, elapsed, expected| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |_| {
                assert_eq!(media_input_active(&ctx, elapsed), expected)
            });
        };
        frame(vec![button(true)], idle, true);
        frame(vec![], idle, true);
        frame(vec![button(false)], idle, true);
        frame(vec![], idle, false);
        frame(vec![], Duration::ZERO, true);
        frame(
            vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -10.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            }],
            idle,
            true,
        );
    }

    #[test]
    fn cancellation_during_publication_stops_subsequent_updates_and_completion() {
        let (tx, rx) = bounded(3);
        let cancelled = Arc::new(AtomicBool::new(false));
        assert!(publish(
            &tx,
            1,
            &cancelled,
            &egui::Context::default(),
            |send| {
                send(1);
                cancelled.store(true, Ordering::Release);
                send(2);
                Some(3)
            }
        ));
        let update = rx.try_recv().unwrap();
        assert_eq!(update.value, 1);
        assert!(update.cancelled.load(Ordering::Acquire));
        assert!(rx.is_empty());
    }
}
