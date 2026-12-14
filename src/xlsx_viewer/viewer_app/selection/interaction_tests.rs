use betteroffice_xlsx::{CellRange, GridGeometry, Sheet, Viewport, WorkbookModel};
use eframe::egui::{self, pos2, vec2, Event, Modifiers, PointerButton, Rect};

use super::super::{tests::ready_app, RenderKey, XlsxViewerApp, XlsxViewportTile};

#[test]
fn mouse_selection_tracks_cells_ranges_headers_and_escape() {
    let ctx = egui::Context::default();
    let mut app = ready_app();
    let viewport = Viewport {
        x: 0.0,
        y: 0.0,
        width: 800.0,
        height: 500.0,
    };
    app.accept_rendered_pixels(
        &ctx,
        RenderKey {
            sheet_index: 0,
            viewport,
            zoom: app.zoom,
        },
        GridGeometry::new(&Sheet::new("Sheet"), &WorkbookModel::default().styles),
        vec![XlsxViewportTile {
            viewport,
            body_offset_x: 0.0,
            body_offset_y: 0.0,
            frozen_width: 0.0,
            frozen_height: 0.0,
            width: 1,
            height: 1,
            rgba: vec![255; 4],
        }],
    );
    let draw = |app: &mut XlsxViewerApp, modifiers, events| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(640.0, 360.0))),
            events,
            modifiers,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            app.handle_selection_shortcuts(ui.ctx());
            app.show_sheet(ui);
        })
    };
    let output = draw(&mut app, Modifiers::NONE, vec![]);
    let header = |name: &str| {
        output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(text) if text.galley.job.text == name => {
                    Some(s.clip_rect.center())
                }
                _ => None,
            })
            .unwrap()
    };
    let a1 = pos2(header("A").x, header("1").y);
    let c2 = pos2(header("C").x, header("2").y);
    let button = |pos, pressed, modifiers| Event::PointerButton {
        pos,
        pressed,
        modifiers,
        button: PointerButton::Primary,
    };
    let click = |app: &mut XlsxViewerApp, pos, modifiers| {
        draw(
            app,
            modifiers,
            vec![Event::PointerMoved(pos), button(pos, true, modifiers)],
        );
        draw(app, modifiers, vec![button(pos, false, modifiers)]);
    };
    let range = |s| CellRange::parse_a1(s).unwrap();
    click(&mut app, a1, Modifiers::NONE);
    assert_eq!(app.selection.ranges, [range("A1")]);
    let previous_generation = app.selection_generation;
    click(&mut app, c2, Modifiers::CTRL);
    assert_eq!(app.selection.ranges, [range("A1"), range("C2")]);
    assert_ne!(app.selection_generation, previous_generation);
    click(&mut app, c2, Modifiers::NONE);
    click(&mut app, a1, Modifiers::SHIFT);
    assert_eq!(app.selection.ranges, [range("A1:C2")]);
    app.merges = vec![range("B2:C2")];
    click(&mut app, c2, Modifiers::NONE);
    assert_eq!(app.selection.ranges, [range("B2:C2")]);
    click(&mut app, a1, Modifiers::SHIFT);
    assert_eq!(app.selection.ranges, [range("A1:C2")]);
    click(&mut app, header("B"), Modifiers::NONE);
    assert_eq!(app.selection.ranges, [range("B1:B1048576")]);
    click(&mut app, header("D"), Modifiers::SHIFT);
    assert_eq!(app.selection.ranges, [range("B1:D1048576")]);
    click(&mut app, header("2"), Modifiers::NONE);
    assert_eq!(app.selection.ranges, [range("A2:XFD2")]);
    draw(
        &mut app,
        Modifiers::NONE,
        vec![Event::PointerMoved(a1), button(a1, true, Modifiers::NONE)],
    );
    draw(&mut app, Modifiers::NONE, vec![Event::PointerMoved(c2)]);
    assert_eq!(app.selection.ranges, [range("A1:C2")]);
    draw(
        &mut app,
        Modifiers::NONE,
        vec![Event::PointerMoved(pos2(720.0, c2.y))],
    );
    assert!(app.selection.ranges[0].end.col > 2);
    draw(&mut app, Modifiers::NONE, vec![Event::PointerMoved(c2)]);
    draw(
        &mut app,
        Modifiers::NONE,
        vec![button(c2, false, Modifiers::NONE)],
    );
    assert_eq!(app.selection.ranges, [range("A1:C2")]);
    draw(
        &mut app,
        Modifiers::NONE,
        vec![Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(app.selection.ranges.is_empty());
}
