use crate::ui::views::common::TOOLTIP_DELAY_SECS;
use eframe::egui;
use std::path::Path;
use std::time::Duration;

#[derive(Clone, Copy)]
struct Hover {
    item: egui::Id,
    last_pass: u64,
    start: f64,
}

/// A virtualized row can leave the viewport without a final hover-out event.
/// Track only the hovered item and require consecutive passes in this viewport.
pub(crate) fn tooltip_ready(
    ctx: &egui::Context,
    widget: egui::Id,
    path: &Path,
    hovering: bool,
) -> bool {
    if !hovering || crate::ui::context_menu::should_suppress_tooltips(ctx) {
        return false;
    }
    let id = egui::Id::new(("file_view_hover", ctx.viewport_id()));
    let item = widget.with(path);
    let pass = ctx.cumulative_pass_nr();
    let now = ctx.input(|input| input.time);
    let start = ctx.data_mut(|data| {
        let hover = data.get_temp_mut_or_insert_with(id, || Hover {
            item,
            last_pass: pass,
            start: now,
        });
        if hover.item != item || pass.saturating_sub(hover.last_pass) > 1 {
            hover.item = item;
            hover.start = now;
        }
        hover.last_pass = pass;
        hover.start
    });
    let elapsed = (now - start) as f32;
    if elapsed < TOOLTIP_DELAY_SECS {
        ctx.request_repaint_after(Duration::from_secs_f32(TOOLTIP_DELAY_SECS - elapsed + 0.01));
        return false;
    }
    true
}

#[test]
fn tooltip_waits_for_the_same_item_and_restarts_after_suppression() {
    let ctx = egui::Context::default();
    let frame = |time, widget, path: &str, hovering| {
        let mut ready = false;
        let input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            ready = tooltip_ready(ui.ctx(), egui::Id::new(widget), Path::new(path), hovering);
        });
        ready
    };
    let delay = f64::from(TOOLTIP_DELAY_SECS);
    assert!(!frame(0.0, 1, "a.png", true));
    assert!(!frame(delay / 2.0, 1, "a.png", true));
    assert!(frame(delay, 1, "a.png", true));
    assert!(!frame(delay, 2, "a.png", true));
    assert!(frame(2.0 * delay, 2, "a.png", true));
    let now = 2.0 * delay;
    assert!(!frame(now, 2, "b.png", true));
    // A virtualized item may disappear without ever receiving a hover-out.
    assert!(!frame(now, 1, "a.png", true));
    crate::ui::context_menu::set_tooltip_suppression(&ctx, true);
    assert!(!frame(now + delay, 1, "a.png", true));
    crate::ui::context_menu::set_tooltip_suppression(&ctx, false);
    assert!(!frame(now + delay, 1, "a.png", true));
    assert!(!frame(now + 2.0 * delay, 1, "a.png", false));
    assert!(!frame(now + 2.0 * delay, 1, "a.png", true));
}
