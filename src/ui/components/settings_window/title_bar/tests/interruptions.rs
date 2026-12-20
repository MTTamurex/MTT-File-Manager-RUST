use super::*;

#[test]
fn losing_window_focus_cancels_a_press_even_if_focus_returns_before_release() {
    for same_frame in [true, false] {
        let ctx = context();
        let mut frame = header_frames(&ctx);
        frame(320.0, vec![]);
        let pos = ctx.interactive_rects_last_pass()[0].center();
        let mut events = vec![
            Event::PointerMoved(pos),
            button(pos, true),
            Event::WindowFocused(false),
        ];
        if !same_frame {
            assert!(frame(320.0, std::mem::take(&mut events)).1);
        }
        events.extend([Event::WindowFocused(true), button(pos, false)]);
        let (output, open) = frame(320.0, events);
        assert!(open, "same frame: {same_frame}");
        assert!(!reported_close(&output));
        assert!(!frame(320.0, vec![button(pos, true), button(pos, false)]).1);
    }
}

#[test]
fn a_canceled_touch_is_distinct_from_a_tap_followed_by_pointer_gone() {
    for (canceled, separate) in [(true, false), (true, true), (false, false)] {
        let ctx = context();
        let mut frame = header_frames(&ctx);
        frame(320.0, vec![]);
        let pos = ctx.interactive_rects_last_pass()[0].center();
        frame(320.0, vec![Event::PointerMoved(pos), button(pos, true)]);
        let mut events = vec![button(pos, false), Event::PointerGone];
        if canceled {
            events.reverse();
        }
        if separate {
            assert!(frame(320.0, vec![events.remove(0)]).1);
        }
        let (output, open) = frame(320.0, events);
        assert_eq!(open, canceled);
        assert_eq!(reported_close(&output), !canceled);
    }
}
