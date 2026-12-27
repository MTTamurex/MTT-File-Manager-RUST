use eframe::egui::{self, Rect, Sense, Ui};

use super::geometry::{COLUMN_WIDTH, SCROLLBAR_HEIGHT};

pub(super) fn apply_input(
    ui: &Ui,
    viewport_rect: Rect,
    scroll_x: &mut f32,
    max_scroll: f32,
    global_search_active: bool,
    interpolation_enabled: bool,
) {
    let pointer_over = ui.ctx().pointer_hover_pos().is_some_and(|pos| {
        viewport_rect.contains(pos)
            && ui
                .ctx()
                .layer_id_at(pos)
                .is_none_or(|layer| layer.order == egui::Order::Background)
    });
    if pointer_over && !global_search_active {
        let viewport_h = viewport_rect.height();
        let delta = ui.input(|input| {
            if interpolation_enabled {
                input.smooth_scroll_delta
            } else {
                crate::ui::views::common::raw_wheel_delta(input, viewport_h)
            }
        });
        let horizontal_delta = if delta.x.abs() > 0.01 {
            delta.x
        } else {
            delta.y
        };
        *scroll_x -= horizontal_delta * 5.0;
    }
    *scroll_x = scroll_x.clamp(0.0, max_scroll);
}

pub(super) fn selected_scroll_offset(
    requested: bool,
    selected_item: impl FnOnce() -> Option<usize>,
    rows_per_column: usize,
    viewport_width: f32,
    max_scroll: f32,
    scroll_x: f32,
) -> f32 {
    // Looking up a grouped selection can visit every preceding section.
    if !requested || max_scroll <= 0.0 {
        return scroll_x;
    }
    let Some(index) = selected_item() else {
        return scroll_x;
    };
    let item_left = (index / rows_per_column) as f32 * COLUMN_WIDTH;
    let item_right = item_left + COLUMN_WIDTH;
    if item_left < scroll_x {
        item_left
    } else if item_right > scroll_x + viewport_width {
        (item_right - viewport_width).clamp(0.0, max_scroll)
    } else {
        scroll_x
    }
}

#[test]
fn grouped_selection_is_resolved_only_when_navigation_can_scroll() {
    let unused = || panic!("unexpected selection lookup");
    let width = COLUMN_WIDTH;
    assert_eq!(
        selected_scroll_offset(false, unused, 3, width, width, 5.0),
        5.0
    );
    assert_eq!(
        selected_scroll_offset(true, unused, 3, width, 0.0, 0.0),
        0.0
    );
    assert_eq!(
        selected_scroll_offset(true, || Some(5), 3, width, width, 0.0),
        width
    );
    assert_eq!(
        selected_scroll_offset(true, || Some(2), 3, width, width, width),
        0.0
    );
}

pub(super) fn render_scrollbar(
    ui: &mut Ui,
    available_rect: Rect,
    content_width: f32,
    max_scroll: f32,
    scroll_x: &mut f32,
) {
    let track = Rect::from_min_size(
        egui::pos2(
            available_rect.left(),
            available_rect.bottom() - SCROLLBAR_HEIGHT,
        ),
        egui::vec2(available_rect.width(), SCROLLBAR_HEIGHT),
    );
    let response = ui.interact(
        track,
        ui.id().with("column_list_scrollbar"),
        Sense::click_and_drag(),
    );
    let handle_width = (track.width() / content_width * track.width())
        .max(30.0)
        .min(track.width());
    let travel = (track.width() - handle_width).max(1.0);

    let previous_scroll = *scroll_x;
    if response.dragged() || response.clicked() {
        if let Some(pos) = ui.input(|input| input.pointer.interact_pos()) {
            *scroll_x = ((pos.x - track.left() - handle_width * 0.5) / travel * max_scroll)
                .clamp(0.0, max_scroll);
        }
    }
    if (*scroll_x - previous_scroll).abs() > 0.1 {
        ui.ctx().request_repaint();
    }

    let handle_left = track.left() + (*scroll_x / max_scroll) * travel;
    let handle = Rect::from_min_size(
        egui::pos2(handle_left, track.top() + 4.0),
        egui::vec2(handle_width, 6.0),
    );

    let color = ui
        .visuals()
        .widgets
        .inactive
        .fg_stroke
        .color
        .gamma_multiply(0.65);
    ui.painter().rect_filled(handle, 3.0, color);
}
