use super::required_width;
use eframe::egui;

#[test]
fn renaming_reveals_the_name_column_after_it_has_been_moved_offscreen() {
    assert_eq!(super::offset_to_reveal(0.0, 400.0, 600.0, 160.0), 360.0);
    assert_eq!(super::offset_to_reveal(700.0, 400.0, 600.0, 160.0), 600.0);
    assert_eq!(super::offset_to_reveal(0.0, 400.0, 600.0, 800.0), 600.0);
    assert_eq!(super::offset_to_reveal(300.0, 400.0, 400.0, 160.0), 300.0);
}

#[test]
fn fitted_columns_keep_viewport_width() {
    assert_eq!(required_width([100.0; 3], 400.0), 400.0);
}

#[test]
fn manual_columns_overflow_instead_of_shrinking() {
    let columns = [300.0, 170.0, 120.0, 100.0];
    assert_eq!(required_width(columns, 400.0), 698.0);
    assert_eq!(required_width(columns, 900.0), 900.0);
}

#[test]
fn only_visible_columns_contribute_to_horizontal_overflow() {
    assert_eq!(required_width([300.0, 170.0, 100.0], 400.0), 578.0);
    assert_eq!(
        required_width([300.0, 170.0, 120.0, 100.0, 80.0], 400.0),
        778.0
    );
}

#[test]
fn clipped_property_columns_do_not_request_metadata_or_change_the_scroll_extent() {
    use super::super::{columns::ColumnCell, ColumnWidths};
    use crate::domain::list_columns::{ColumnId, PropertyId};

    let property = |pid| ColumnId::Property(PropertyId { fmtid: 0, pid });
    let rect = egui::Rect::from_min_size(egui::pos2(50.0, 0.0), egui::vec2(200.0, 90.0));
    let mut widths = ColumnWidths {
        name: 100.0,
        name_offset: 300.0,
        cells: [property(1), property(2), property(3), ColumnId::Name]
            .into_iter()
            .enumerate()
            .map(|(i, id)| ColumnCell {
                id,
                offset: i as f32 * 100.0,
                width: 100.0,
            })
            .collect(),
    };
    let (_, extent) = super::row_layout(rect, rect.width(), rect, 100.0, &mut widths);
    assert_eq!(extent, 408.0);
    assert_eq!(widths.name_offset, 300.0);
    let cells: Vec<_> = widths.cells.iter().map(|cell| cell.id).collect();
    assert_eq!(cells, [property(2), property(3)]);
    let mut clip = rect;
    clip.min.x += 100.0;
    super::row_layout(rect, rect.width(), clip, 100.0, &mut widths);
    assert_eq!(widths.cells.len(), 1);
    assert_eq!(widths.cells[0].id, property(3));
}

#[test]
fn horizontal_offset_is_clamped_after_resizing_or_reenabling_autofit() {
    let ctx = egui::Context::default();
    let mut scroll_x = 500.0;
    let _ = ctx.run_ui(Default::default(), |ui| {
        let rect = ui.available_rect_before_wrap();
        super::prepare_scrollbar(ui, rect, rect.width() + 200.0, &mut scroll_x, false, false);
        assert_eq!(scroll_x, 200.0);
        super::prepare_scrollbar(ui, rect, rect.width(), &mut scroll_x, false, false);
        assert_eq!(scroll_x, 0.0);
    });
}

#[test]
fn horizontal_wheel_scrolls_only_when_global_search_is_closed() {
    for global_search_active in [false, true] {
        let ctx = egui::Context::default();
        let mut scroll_x = 0.0;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 400.0),
            )),
            events: vec![
                egui::Event::PointerMoved(egui::pos2(100.0, 100.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(-20.0, 0.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            let rect = ui.available_rect_before_wrap();
            super::prepare_scrollbar(
                ui,
                rect,
                rect.width() + 300.0,
                &mut scroll_x,
                global_search_active,
                false,
            );
        });
        assert_eq!(scroll_x, if global_search_active { 0.0 } else { 100.0 });
    }
}

fn scrollbar_frame(ctx: &egui::Context, scroll_x: &mut f32, events: Vec<egui::Event>) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(600.0, 400.0),
        )),
        events,
        ..Default::default()
    };
    let _ = ctx.run_ui(input, |ui| {
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(400.0, 200.0));
        super::prepare_scrollbar(ui, rect, 800.0, scroll_x, false, false);
    });
}

#[test]
fn dragging_thumb_from_its_edge_does_not_jump_to_pointer_center() {
    let ctx = egui::Context::default();
    let mut scroll_x = 100.0;
    // The thumb spans x=60..260. Grab near its left edge, not its center.
    let press = egui::pos2(80.0, 203.0);
    scrollbar_frame(&ctx, &mut scroll_x, vec![egui::Event::PointerMoved(press)]);
    scrollbar_frame(
        &ctx,
        &mut scroll_x,
        vec![egui::Event::PointerButton {
            pos: press,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    scrollbar_frame(
        &ctx,
        &mut scroll_x,
        vec![egui::Event::PointerMoved(egui::pos2(90.0, 203.0))],
    );
    assert_eq!(scroll_x, 120.0);
    scrollbar_frame(&ctx, &mut scroll_x, vec![]);
    assert_eq!(scroll_x, 120.0);
}

#[test]
fn clicking_scrollbar_track_moves_to_the_clicked_position() {
    let ctx = egui::Context::default();
    let mut scroll_x = 0.0;
    let click = egui::pos2(390.0, 203.0);
    scrollbar_frame(&ctx, &mut scroll_x, vec![egui::Event::PointerMoved(click)]);
    for pressed in [true, false] {
        scrollbar_frame(
            &ctx,
            &mut scroll_x,
            vec![egui::Event::PointerButton {
                pos: click,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }],
        );
    }
    assert_eq!(scroll_x, 400.0);
}

#[test]
fn clicking_thumb_without_dragging_preserves_scroll_offset() {
    let ctx = egui::Context::default();
    let mut scroll_x = 100.0;
    let click = egui::pos2(80.0, 203.0);
    scrollbar_frame(&ctx, &mut scroll_x, vec![egui::Event::PointerMoved(click)]);
    for pressed in [true, false] {
        scrollbar_frame(
            &ctx,
            &mut scroll_x,
            vec![egui::Event::PointerButton {
                pos: click,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }],
        );
    }
    assert_eq!(scroll_x, 100.0);
}
