use super::*;
use eframe::egui;

#[test]
fn visible_row_text_sits_one_physical_pixel_below_center() {
    for (dpi, scale) in [(1.0, 1.0), (1.25, 0.75), (2.0, 1.5)] {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        crate::ui::fonts::install_manager_fonts(&mut fonts);
        crate::ui::fonts::sizing::apply(&mut fonts, scale);
        ctx.set_fonts(fonts);
        ctx.set_pixels_per_point(dpi);

        for (size, text) in [(12.0, "My folder"), (12.0, "42 MB"), (13.0, "Água")] {
            let mut row = egui::Rect::NOTHING;
            let output = ctx.run_ui(Default::default(), |ui| {
                let height = crate::ui::fonts::layout::row_height(ui, 24.0, size, 6.0);
                row = egui::Rect::from_min_size(Pos2::new(32.0, 8.0), egui::vec2(200.0, height));
                paint_row_text(
                    ui,
                    row.left_center(),
                    text.into(),
                    FontId::proportional(size),
                    Color32::WHITE,
                );
            });
            let label = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(label) if label.galley.text() == text => Some(label),
                    _ => None,
                })
                .expect("row label");
            let ink = label.visual_bounding_rect();
            assert_eq!(label.pos.x, row.left());
            let offset_px = (ink.center().y - row.center().y) * dpi;
            assert!((offset_px - 1.0).abs() < 0.01);
            assert!(ink.top() > row.top() + 2.0 && ink.bottom() < row.bottom() - 2.0);
        }
    }
}

#[test]
fn font_changes_clear_both_width_and_truncation_caches() {
    FONT_WIDTH_CACHE.with(|cache| cache.borrow_mut().put(1, 42.0));
    TRUNCATION_CACHE.with(|cache| cache.borrow_mut().put(1, "Sample…".into()));
    clear_font_metrics_cache();
    FONT_WIDTH_CACHE.with(|cache| assert!(cache.borrow().is_empty()));
    TRUNCATION_CACHE.with(|cache| assert!(cache.borrow().is_empty()));
}

#[test]
fn middle_ellipsis_keeps_both_ends() {
    assert_eq!(super::middle_split(5), (3, 2));
    assert_eq!(super::middle_split(4), (2, 2));
    assert_eq!(super::middle_split(0), (0, 0));
}

#[test]
fn longest_fit_finds_the_largest_count_that_fits() {
    assert_eq!(super::longest_fit(10, |count| count <= 7), 7);
    assert_eq!(super::longest_fit(10, |count| count == 0), 0);
    assert_eq!(super::longest_fit(10, |_| true), 10);
}
