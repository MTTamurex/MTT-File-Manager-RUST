use super::*;
use crate::document_viewer::virtual_layout::PageLayout;
use crate::docx_viewer::search::{SearchBounds, SearchMatch};

fn reading_input() -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        )),
        ..Default::default()
    }
}

fn draw_reading_area(
    ctx: &egui::Context,
    app: &mut DocxViewerApp,
    manual_offset: Option<egui::Vec2>,
) -> egui::Vec2 {
    let mut offset = egui::Vec2::ZERO;
    let _ = ctx.run_ui(reading_input(), |root_ui| {
        egui::CentralPanel::default().show(root_ui, |ui| {
            let scroll_id = ui.make_persistent_id(egui::IdSalt::new(READING_SCROLL_ID));
            if let Some(offset) = manual_offset {
                let mut state = egui::scroll_area::State::load(ui.ctx(), scroll_id).unwrap();
                state.offset = offset;
                state.store(ui.ctx(), scroll_id);
            }
            let _ = app.show_pages(ui);
            offset = egui::scroll_area::State::load(ui.ctx(), scroll_id)
                .unwrap()
                .offset;
        });
    });
    offset
}

#[test]
fn floating_search_panel_moves_away_from_the_active_match() {
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::init_workers::font_definitions_with_embedded_icons());
    let mut app = DocxViewerApp::new(std::path::PathBuf::new(), false);
    app.page_sizes = vec![(900.0, 900.0)];
    app.set_custom_zoom(1.0);
    app.search_active = true;

    let draw = |app: &mut DocxViewerApp| {
        let mut visible_match = None;
        for _ in 0..2 {
            let _ = ctx.run_ui(reading_input(), |root_ui| {
                let reading = egui::CentralPanel::default().show(root_ui, |ui| app.show_pages(ui));
                visible_match = reading.inner;
                app.show_search_panel(&ctx, reading.response.rect, visible_match);
            });
        }
        let panel = ctx
            .memory(|memory| memory.area_rect(egui::Id::new("docx_search_panel")))
            .unwrap();
        (visible_match, panel)
    };
    let (_, default_panel) = draw(&mut app);
    let found = SearchMatch {
        page_index: 0,
        bounds: SearchBounds::new(720.0, 22.0, 770.0, 32.0),
    };
    app.search_results.push(found);
    app.scroll_to_match = Some(found);

    let (visible_match, panel) = draw(&mut app);
    let visible_match = visible_match.unwrap();
    assert!(default_panel.intersect(visible_match).is_positive());
    assert!(!panel.intersect(visible_match).is_positive());
    assert_eq!(app.viewport_origin.y, 0.0);

    app.search_results.clear();
    let (_, panel) = draw(&mut app);
    assert_eq!(panel.top(), default_panel.top());
    assert_eq!(panel.right(), default_panel.right());
}

#[test]
fn zoom_keeps_the_selected_right_page_in_view() {
    let ctx = egui::Context::default();
    let mut app = DocxViewerApp::new(std::path::PathBuf::new(), false);
    app.page_layout = PageLayout::TwoPage;
    app.page_sizes = vec![(600.0, 800.0); 2];
    app.set_custom_zoom(0.5);
    app.set_page(1);
    assert_eq!(draw_reading_area(&ctx, &mut app, None).x, 0.0);

    app.set_custom_zoom(2.0);

    assert_eq!(draw_reading_area(&ctx, &mut app, None).x, 1212.0);
    assert_eq!(app.current_page, 1);
}

#[test]
fn jumping_to_a_shorter_page_scrolls_to_its_top() {
    let ctx = egui::Context::default();
    let mut app = DocxViewerApp::new(std::path::PathBuf::new(), false);
    app.page_layout = PageLayout::TwoPage;
    app.page_sizes = vec![(600.0, 1200.0), (600.0, 400.0)];
    app.set_custom_zoom(2.0);
    app.set_page(1);

    assert_eq!(
        draw_reading_area(&ctx, &mut app, None),
        egui::vec2(1212.0, 800.0)
    );
    assert_eq!(app.current_page, 1);
}

#[test]
fn manual_scrolling_and_zoom_follow_the_visible_column() {
    let ctx = egui::Context::default();
    let mut app = DocxViewerApp::new(std::path::PathBuf::new(), false);
    app.page_layout = PageLayout::TwoPage;
    app.page_sizes = vec![(600.0, 800.0); 4];
    app.set_custom_zoom(2.0);
    app.set_page(0);
    draw_reading_area(&ctx, &mut app, None);

    draw_reading_area(&ctx, &mut app, Some(egui::vec2(1212.0, 0.0)));
    assert_eq!(app.current_page, 1);

    draw_reading_area(&ctx, &mut app, Some(egui::vec2(1212.0, 1700.0)));
    assert_eq!(app.current_page, 3);

    app.set_custom_zoom(3.0);
    assert_eq!(draw_reading_area(&ctx, &mut app, None).x, 1812.0);
    assert_eq!(app.current_page, 3);
}

#[test]
fn horizontal_scrolling_keeps_the_active_spread_when_two_are_visible() {
    let ctx = egui::Context::default();
    let mut app = DocxViewerApp::new(std::path::PathBuf::new(), false);
    app.page_layout = PageLayout::TwoPage;
    app.page_sizes = vec![(900.0, 250.0); 4];
    app.set_custom_zoom(1.0);
    app.set_page(3);
    assert_eq!(
        draw_reading_area(&ctx, &mut app, None),
        egui::vec2(912.0, 0.0)
    );

    draw_reading_area(&ctx, &mut app, Some(egui::vec2(920.0, 0.0)));
    assert_eq!(app.current_page, 3);

    draw_reading_area(&ctx, &mut app, Some(egui::Vec2::ZERO));
    assert_eq!(app.current_page, 2);

    app.set_custom_zoom(2.0);
    assert!(draw_reading_area(&ctx, &mut app, None).y > 0.0);
    assert_eq!(app.current_page, 2);
}

#[test]
fn reveals_the_right_page_and_search_matches_in_a_zoomed_spread() {
    let page = PageGeometry {
        scale: 2.0,
        size: egui::vec2(1200.0, 1600.0),
    };
    let rows = PageLayout::TwoPage.rows(vec![page, page], 8.0);
    let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let page_rect = rows
        .page_rect(1, rows.content_width(viewport.width()))
        .unwrap();
    let page_delta = horizontal_reveal_delta(viewport, page_rect);
    assert_eq!(page_delta, -1212.0);

    let match_rect = egui::Rect::from_min_size(
        page_rect.min + egui::vec2(950.0, 200.0),
        egui::vec2(80.0, 20.0),
    );
    let page_viewport = viewport.translate(egui::vec2(-page_delta, 0.0));
    let match_delta = horizontal_reveal_delta(page_viewport, match_rect);
    assert_eq!(match_delta, -230.0);
    let shifted_viewport = page_viewport.translate(egui::vec2(-match_delta, 0.0));
    assert!(shifted_viewport.contains_rect(match_rect));
    assert_eq!(horizontal_reveal_delta(shifted_viewport, match_rect), 0.0);
}
