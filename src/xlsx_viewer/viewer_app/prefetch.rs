use betteroffice_xlsx::{SheetInfo, Viewport};
use eframe::egui::{pos2, vec2, Rect};

use super::RenderKey;

// Budget 16 MiB of extra RGBA pixels for the cached viewport.
const EXTRA_PIXELS: f32 = 4.0 * 1024.0 * 1024.0;
const MAX_SIDE: f32 = 4096.0;

fn bounds(view: Viewport) -> Rect {
    Rect::from_min_size(pos2(view.x, view.y), vec2(view.width, view.height))
}

// A finished request may still cover the new position after a scroll or resize.
pub(super) fn useful(result: RenderKey, visible: RenderKey, cached: Option<RenderKey>) -> bool {
    if result.sheet_index != visible.sheet_index || result.zoom != visible.zoom {
        return false;
    }
    let screen = bounds(visible.viewport);
    let area = |key: RenderKey| {
        let overlap = bounds(key.viewport).intersect(screen);
        overlap.width().max(0.0) * overlap.height().max(0.0)
    };
    bounds(result.viewport).contains_rect(screen) || area(result) > cached.map_or(0.0, area)
}

pub(super) fn next(
    visible: RenderKey,
    cached: RenderKey,
    sheet: &SheetInfo,
    disabled: bool,
) -> Option<RenderKey> {
    let screen = bounds(visible.viewport);
    let ready = bounds(cached.viewport);
    if disabled {
        return (!ready.contains_rect(screen)).then_some(visible);
    }

    // Grow up to twice the visible size. At a sheet edge put the spare space
    // on the other side, so opening at A1 prepares the area below and right.
    let factor = (1.0 + EXTRA_PIXELS / screen.area()).sqrt().min(2.0);
    let axis = |start: f32, size: f32, extent: f32| {
        let length = (size * factor).min(MAX_SIDE).floor().min(extent).max(size);
        if length == size {
            return (start, size);
        }
        let margin = (length - size) * 0.5;
        let origin = (start - margin)
            .floor()
            .clamp(0.0, (extent - length).max(0.0));
        (origin, length)
    };
    let v = visible.viewport;
    let (x, width) = axis(v.x, v.width, sheet.content_width);
    let (y, height) = axis(v.y, v.height, sheet.content_height);
    let viewport = Viewport {
        x,
        y,
        width,
        height,
    };
    // Refill before the viewport reaches the edge, not on every wheel event.
    let guard = (bounds(viewport).size() - screen.size()) * 0.25;
    let needed = screen.expand2(guard).intersect(bounds(viewport));
    if cached.viewport == viewport || ready.contains_rect(needed) {
        None
    } else {
        Some(RenderKey {
            viewport,
            ..visible
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::ready_app;
    use super::*;

    fn view(x: f32, y: f32, width: f32, height: f32) -> RenderKey {
        RenderKey {
            sheet_index: 0,
            viewport: Viewport {
                x,
                y,
                width,
                height,
            },
            zoom: 1.2,
        }
    }

    #[test]
    fn small_sheet_is_ready_for_scroll_and_maximize_after_first_fill() {
        let mut sheet = ready_app().sheet_info.unwrap();
        sheet.content_width = 1100.5;
        sheet.content_height = 730.0;
        let initial = view(0.0, 0.0, 950.0, 570.0);
        let fill = next(initial, initial, &sheet, false).unwrap();
        for visible in [
            view(100.0, 150.0, 950.0, 570.0),
            view(0.0, 0.0, 1100.5, 730.0),
        ] {
            assert!(useful(fill, visible, Some(initial)));
            assert!(bounds(fill.viewport).contains_rect(bounds(visible.viewport)));
            assert!(next(visible, fill, &sheet, false).is_none());
        }
    }

    #[test]
    fn scrolled_and_resized_window_draws_from_the_same_texture() {
        use super::super::XlsxViewportTile;
        use betteroffice_xlsx::{GridGeometry, Sheet, WorkbookModel};
        use eframe::egui;

        let ctx = egui::Context::default();
        let mut app = ready_app();
        let draw = |app: &mut super::super::XlsxViewerApp, size| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| app.show_sheet(ui))
        };
        let _ = draw(&mut app, vec2(800.0, 500.0));
        let visible = app.latest_render_key.unwrap();
        let cached = next(visible, visible, app.sheet_info.as_ref().unwrap(), false).unwrap();
        let grid = GridGeometry::new(&Sheet::new("Sheet"), &WorkbookModel::default().styles);
        app.accept_rendered_pixels(
            &ctx,
            cached,
            grid,
            vec![XlsxViewportTile {
                viewport: cached.viewport,
                body_offset_x: 0.0,
                body_offset_y: 0.0,
                frozen_width: 0.0,
                frozen_height: 0.0,
                width: 1,
                height: 1,
                rgba: vec![255; 4],
            }],
        );
        app.scroll_to_position = Some((90.0, 120.0));
        let output = draw(&mut app, vec2(1000.0, 650.0));
        let current = app.latest_render_key.unwrap().viewport;
        assert!(current.y > 100.0 && current.width > visible.viewport.width);
        let id = app.texture.as_ref().unwrap().tiles[0].texture.id();
        let (image, clip) = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == id => {
                    Some((mesh.calc_bounds(), s.clip_rect))
                }
                _ => None,
            })
            .unwrap();
        assert!(image.contains_rect(clip));
        assert!((clip.top() - image.top() - current.y * app.zoom).abs() < 0.1);
    }

    #[test]
    fn refresh_starts_before_cache_runs_out_and_survives_more_scrolling() {
        let sheet = ready_app().sheet_info.unwrap();
        let initial = view(0.0, 0.0, 600.0, 400.0);
        let cached = next(initial, initial, &sheet, false).unwrap();
        assert!(next(view(0.0, 100.0, 600.0, 400.0), cached, &sheet, false).is_none());
        let near_edge = view(0.0, 340.0, 600.0, 400.0);
        assert!(bounds(cached.viewport).contains_rect(bounds(near_edge.viewport)));
        let refill = next(near_edge, cached, &sheet, false).unwrap();
        let moved = view(0.0, 450.0, 600.0, 400.0);
        assert!(useful(refill, moved, Some(cached)));
        assert!(!useful(cached, moved, Some(refill)));
        assert!(!useful(refill, RenderKey { zoom: 1.0, ..moved }, None));
        assert!(!useful(
            refill,
            RenderKey {
                sheet_index: 1,
                ..moved
            },
            None
        ));
        assert!(next(near_edge, cached, &sheet, true).is_none());
        assert!(next(moved, cached, &sheet, true) == Some(moved));
    }
}
