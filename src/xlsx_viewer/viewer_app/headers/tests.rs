use betteroffice_xlsx::{GridGeometry, Sheet, Viewport, WorkbookModel};
use eframe::egui::{self, pos2, vec2, Rect, Shape};

use super::super::{tests::ready_app, RenderKey, XlsxViewportTile};

#[test]
fn scrolling_cached_pixels_respects_frozen_headers_and_hidden_cells() {
    let ctx = egui::Context::default();
    let mut sheet = Sheet::new("Sheet");
    sheet.col_widths.insert(25, 0.0); // Z
    sheet.row_heights.insert(3, 0.0);
    sheet.col_widths.insert(26, 15.0);
    sheet.row_heights.insert(4, 24.0);

    for zoom in [1.0, 1.5] {
        let grid = GridGeometry::new(&sheet, &WorkbookModel::default().styles);
        let frozen = vec2(grid.col_x(1), grid.row_y(1));
        let scroll = vec2(grid.col_x(24), grid.row_y(2)) - frozen;
        let viewport = Viewport {
            x: scroll.x - 12.0,
            y: scroll.y - 8.0,
            width: 400.0,
            height: 200.0,
        };
        let mut app = ready_app();
        app.zoom = zoom;
        app.scroll_to_position = Some((scroll.x, scroll.y));
        let aa = (grid.col_x(26) - scroll.x) * zoom;
        let fifth = (grid.row_y(4) - scroll.y) * zoom;
        app.accept_rendered_pixels(
            &ctx,
            RenderKey {
                sheet_index: 0,
                viewport,
                zoom,
            },
            grid,
            vec![XlsxViewportTile {
                viewport,
                body_offset_x: 0.0,
                body_offset_y: 0.0,
                frozen_width: frozen.x,
                frozen_height: frozen.y,
                width: 1,
                height: 1,
                rgba: vec![255; 4],
            }],
        );
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(720.0, 480.0))),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| app.show_sheet(ui));
        let label = |name: &str| {
            output.shapes.iter().find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.job.text == name => Some(s.clip_rect),
                _ => None,
            })
        };
        assert!(label("Z").is_none() && label("4").is_none());
        let first_col = label("A").unwrap();
        let first_row = label("1").unwrap();
        let split = pos2(first_col.right(), first_row.bottom());
        assert!((first_col.width() - frozen.x * zoom).abs() < 0.1);
        assert!((first_row.height() - frozen.y * zoom).abs() < 0.1);
        assert!((label("AA").unwrap().left() - first_col.left() - aa).abs() < 0.1);
        assert!((label("5").unwrap().top() - first_row.top() - fifth).abs() < 0.1);
        let tile_id = app.texture.as_ref().unwrap().tiles[0].texture.id();
        let images: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Mesh(mesh) if mesh.texture_id == tile_id => Some(s.clip_rect.min),
                _ => None,
            })
            .collect();
        assert_eq!(images.len(), 4);
        assert_eq!(images[1].x, split.x);
        assert_eq!(images[2].y, split.y);
        assert_eq!(images[3], split);
    }
}
