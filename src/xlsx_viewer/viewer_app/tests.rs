use std::path::PathBuf;
use std::time::{Duration, Instant};

use betteroffice_xlsx::{SheetId, SheetInfo};
use eframe::egui;

use super::super::renderer::XlsxCellBounds;
use super::toolbar::{snap_zoom, stepped_zoom};
use super::{ViewerStatus, XlsxSearchMatch, XlsxViewerApp};

pub(super) fn ready_app() -> XlsxViewerApp {
    let mut app = XlsxViewerApp::new(PathBuf::new(), false, None);
    app.status = ViewerStatus::Ready;
    app.sheet_names = vec!["Sheet".to_owned()];
    app.sheet_info = Some(SheetInfo {
        sheet_ids: vec!["sheet:0".to_owned()],
        sheet_names: app.sheet_names.clone(),
        active_sheet: SheetId(0),
        content_width: 2400.0,
        content_height: 1600.0,
        frozen_rows: 0,
        frozen_cols: 0,
        initial_scroll_x: 0.0,
        initial_scroll_y: 0.0,
    });
    app
}

#[test]
fn memory_trim_waits_for_viewer_work_to_finish() {
    let mut app = ready_app();
    assert!(!app.memory_trim_has_pending_work());

    app.status = ViewerStatus::Opening;
    assert!(app.memory_trim_has_pending_work());
    app.status = ViewerStatus::Ready;

    app.sheet_info = None;
    assert!(app.memory_trim_has_pending_work());
    app.sheet_info = ready_app().sheet_info;

    app.pending_render = Some(1);
    assert!(app.memory_trim_has_pending_work());
    app.pending_render = None;

    app.search_in_progress = true;
    assert!(app.memory_trim_has_pending_work());
    app.search_in_progress = false;

    app.pending_search_navigation = Some((0.0, 0.0));
    assert!(app.memory_trim_has_pending_work());
}

#[test]
fn search_panel_fits_and_does_not_resize_or_scroll_the_sheet() {
    for (width, scale) in [(190.0, 1.0), (240.0, 1.0), (480.0, 1.5), (1200.0, 2.0)] {
        let ctx = crate::ui::components::settings_ui::context_with_icon_font();
        ctx.set_zoom_factor(scale);
        crate::ui::theme::apply_viewer_visuals(
            &ctx,
            crate::app::navigation_state::ThemeMode::Light,
        );
        let mut app = ready_app();
        app.sheet_names = (1..=30)
            .map(|i| format!("Worksheet with a long name {i}"))
            .collect();
        app.zoom = 1.2;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 600.0));
        let draw = |app: &mut XlsxViewerApp| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| app.show_workbook(ui));
        };
        draw(&mut app);
        // egui applies the scale on the first pass using its previous screen bounds.
        draw(&mut app);
        app.scroll_to_position = Some((120.0, 80.0));
        draw(&mut app);
        let key = app.latest_render_key.unwrap();
        let visible_height = key.viewport.height * key.zoom / ctx.pixels_per_point();
        assert!(
            visible_height > screen.height() * 0.7,
            "worksheet viewport is only {visible_height} pt high at {width} pt wide"
        );
        assert!(key.viewport.x > 0.0 && key.viewport.y > 0.0);

        app.toggle_search();
        draw(&mut app);
        draw(&mut app);
        let panel = ctx
            .memory(|memory| memory.area_rect(egui::Id::new("xlsx_search_panel")))
            .unwrap();
        assert!(
            screen.contains_rect(panel),
            "search panel outside the window: {panel:?}"
        );
        assert!(app.search_input_has_focus);
        assert!(app.latest_render_key == Some(key));
        let search_id = egui::Id::new("xlsx_search_panel");
        assert_eq!(
            ctx.layer_id_at(panel.center()).map(|layer| layer.id),
            Some(search_id)
        );
        assert_ne!(
            ctx.layer_id_at(egui::pos2(20.0, 250.0))
                .map(|layer| layer.id),
            Some(search_id)
        );

        app.last_searched_query = "Match".to_owned();
        app.search_results.push(XlsxSearchMatch {
            sheet_index: 0,
            cell: betteroffice_xlsx::CellRef::new(4, 4),
            address: "Worksheet with a long name 1!XFD1048576".to_owned(),
            text: "Match".repeat(100),
            bounds: XlsxCellBounds {
                left: 140.0,
                top: 100.0,
                right: 185.0,
                bottom: 120.0,
            },
            frozen_rows: 0,
            frozen_cols: 0,
            frozen_width: 0.0,
            frozen_height: 0.0,
            scroll_position: (120.0, 80.0),
        });
        draw(&mut app);
        draw(&mut app);
        let panel = ctx.memory(|memory| memory.area_rect(search_id)).unwrap();
        assert!(
            screen.contains_rect(panel),
            "search result widened the panel: {panel:?}"
        );
        assert!(app.latest_render_key == Some(key));

        app.toggle_search();
        draw(&mut app);
        assert!(app.latest_render_key == Some(key));
    }
}

#[test]
fn search_shortcuts_navigate_between_real_worksheets() {
    let source = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(
        source.path(),
        super::super::renderer::tests::synthetic_xlsx(),
    )
    .unwrap();
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let worker = super::XlsxRenderWorker::spawn(source.path().to_owned())(ctx.clone());
    let mut app = XlsxViewerApp::new(source.path().to_owned(), false, Some(worker));

    let wait_for = |app: &mut XlsxViewerApp, done: fn(&XlsxViewerApp) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done(app) {
            app.poll_worker(&ctx);
            assert!(!matches!(app.status, ViewerStatus::Failed(_)));
            assert!(Instant::now() < deadline, "XLSX worker timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    wait_for(&mut app, |app| matches!(app.status, ViewerStatus::Ready));
    let _ = ctx.run_ui(Default::default(), |ui| app.show_sheet(ui));
    wait_for(&mut app, |app| app.texture.is_some());
    let output = ctx.run_ui(Default::default(), |ui| app.show_sheet(ui));
    assert!(paints_text(&output, "A"));
    assert!(paints_text(&output, "1"));

    let draw = |app: &mut XlsxViewerApp, events| {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| app.show_workbook(ui));
    };
    app.toggle_search();
    draw(&mut app, vec![]);
    draw(&mut app, vec![egui::Event::Text("e".to_owned())]);
    draw(&mut app, vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
    wait_for(&mut app, |app| app.search_results.len() == 2);
    assert_eq!(app.current_match_idx, 0);
    assert_eq!(app.selected_sheet, 0);

    for (modifiers, sheet) in [
        (egui::Modifiers::NONE, 1),
        (egui::Modifiers::SHIFT, 0),
        (egui::Modifiers::NONE, 1),
    ] {
        let input = egui::RawInput {
            modifiers,
            events: vec![key(egui::Key::F3, modifiers)],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| app.show_workbook(ui));
        assert_eq!(app.current_match_idx, sheet);
        assert_eq!(app.selected_sheet, sheet);
    }
    wait_for(&mut app, |app| {
        app.sheet_info
            .as_ref()
            .is_some_and(|info| info.active_sheet == SheetId(1))
            && app.pending_search_navigation.is_none()
    });
}

#[test]
fn a_loading_sheet_scrolls_to_the_latest_search_match() {
    let mut app = ready_app();
    let sheet_info = app.sheet_info.take().unwrap();
    app.sheet_request_generation = 1;
    let mut found = XlsxSearchMatch {
        sheet_index: 0,
        cell: betteroffice_xlsx::CellRef::new(5, 5),
        address: "F6".to_owned(),
        text: "Match".to_owned(),
        bounds: XlsxCellBounds {
            left: 320.0,
            top: 100.0,
            right: 384.0,
            bottom: 120.0,
        },
        frozen_rows: 0,
        frozen_cols: 0,
        frozen_width: 0.0,
        frozen_height: 0.0,
        scroll_position: (320.0, 100.0),
    };
    assert!(app.select_sheet_for_search(&found));
    found.scroll_position = (480.0, 160.0);
    assert!(app.select_sheet_for_search(&found));

    app.accept_sheet_selection(1, Ok(opened(sheet_info)));
    assert_eq!(app.scroll_to_position, Some((480.0, 160.0)));
    assert!(app.pending_search_navigation.is_none());
}

fn opened(sheet_info: SheetInfo) -> super::super::renderer::OpenedWorkbook {
    super::super::renderer::OpenedWorkbook {
        sheet_info,
        merges: Vec::new(),
    }
}

#[test]
fn stale_sheet_responses_leave_the_latest_selection_pending() {
    let mut app = ready_app();
    let latest_info = app.sheet_info.take().unwrap();
    app.sheet_request_generation = 3;
    app.pending_search_navigation = Some((320.0, 100.0));

    // Returning to Sheet 1 produces two responses with the same sheet ID.
    app.accept_sheet_selection(1, Ok(opened(latest_info.clone())));
    let mut other_info = latest_info.clone();
    other_info.active_sheet = SheetId(1);
    app.accept_sheet_selection(2, Ok(opened(other_info)));
    assert_eq!(app.selected_sheet, 0);
    assert!(app.sheet_info.is_none());
    assert_eq!(app.pending_search_navigation, Some((320.0, 100.0)));
    assert!(app.scroll_to_position.is_none());

    app.accept_sheet_selection(3, Ok(opened(latest_info)));
    assert_eq!(app.sheet_info.unwrap().active_sheet, SheetId(0));
    assert_eq!(app.scroll_to_position, Some((320.0, 100.0)));
}

#[test]
fn zoom_slider_uses_existing_steps_and_does_not_invalidate_an_unchanged_view() {
    for zoom in [0.25, 0.3, 1.0, 2.5, 4.0] {
        assert_eq!(snap_zoom(zoom, 0.25), 0.25);
        assert_eq!(snap_zoom(zoom, 4.0), 4.0);
        assert_eq!(snap_zoom(zoom, zoom), zoom);
        assert_eq!(stepped_zoom(zoom, 1), (zoom * 1.2).min(4.0));
    }
    assert_eq!(snap_zoom(1.0, 1.25), 1.2);

    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let mut app = ready_app();
    let _ = ctx.run_ui(Default::default(), |ui| app.show_workbook(ui));
    let key = app.latest_render_key.unwrap();
    app.set_zoom(app.zoom);
    assert!(app.latest_render_key == Some(key));
    app.set_zoom(1.0);
    assert!(app.latest_render_key.is_none());
}

#[test]
fn dragging_the_zoom_slider_commits_only_on_release() {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    ctx.enable_accesskit();
    let mut app = ready_app();
    let draw = |app: &mut XlsxViewerApp, events| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(380.0, 100.0),
            )),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| app.show_status_bar(ui))
    };
    let output = draw(&mut app, vec![]);
    let (slider_id, slider) = output
        .platform_output
        .accesskit_update
        .unwrap()
        .nodes
        .into_iter()
        .find(|(_, node)| node.role() == egui::accesskit::Role::Slider)
        .expect("zoom slider");
    assert!((slider.numeric_value().unwrap() - 120.0).abs() < 0.001);
    assert_eq!(slider.min_numeric_value(), Some(25.0));
    assert_eq!(slider.max_numeric_value(), Some(400.0));
    assert_eq!(slider.value(), Some("120%"));
    assert!(slider.label().is_some());
    let bounds = slider.bounds().unwrap();
    let point = egui::pos2(
        (bounds.x0 + bounds.x1) as f32 * 0.5,
        (bounds.y0 + bounds.y1) as f32 * 0.5,
    );
    let moved = egui::pos2(bounds.x1 as f32 - 14.0, point.y);
    let pointer = |position, pressed| egui::Event::PointerButton {
        pos: position,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    draw(
        &mut app,
        vec![egui::Event::PointerMoved(point), pointer(point, true)],
    );
    let output = draw(&mut app, vec![egui::Event::PointerMoved(moved)]);
    let preview = app.zoom_preview.expect("zoom preview");
    assert!(preview > 1.2);
    assert_eq!(app.zoom, 1.2);
    assert!(paints_text(&output, &format!("{:.0}%", preview * 100.0)));
    draw(&mut app, vec![pointer(moved, false)]);
    assert_eq!(app.zoom, preview);
    assert_eq!(app.zoom_preview, None);

    let output = draw(
        &mut app,
        vec![key(egui::Key::ArrowLeft, egui::Modifiers::NONE)],
    );
    let keyboard_zoom = stepped_zoom(preview, -1);
    assert_eq!(app.zoom, keyboard_zoom);
    assert!(paints_text(
        &output,
        &format!("{:.0}%", keyboard_zoom * 100.0)
    ));

    draw(
        &mut app,
        vec![egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::SetValue,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: slider_id,
                data: Some(egui::accesskit::ActionData::NumericValue(25.0)),
            },
        )],
    );
    assert_eq!(app.zoom, 0.25);
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn paints_text(output: &egui::FullOutput, label: &str) -> bool {
    output.shapes.iter().any(
        |shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == label && !text.galley.elided),
    )
}

#[test]
fn copying_failure_clears_the_previous_success() {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let mut app = ready_app();
    app.update_copy_feedback(&ctx, Ok(()));
    assert!(app.copy_feedback_until.is_some());
    app.update_copy_feedback(&ctx, Err("Test clipboard failure".to_owned()));
    assert!(app.copy_feedback_until.is_none());
    let output = ctx.run_ui(Default::default(), |ui| app.show_toolbar(ui));
    assert!(paints_text(&output, "Test clipboard failure"));
    app.clear_selection();
    assert!(app.copy_error.is_none());
}

#[test]
fn footer_keeps_the_sheet_count_in_the_compact_label_when_possible() {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let mut app = ready_app();
    app.sheet_names = (1..=30).map(|i| format!("Worksheet {i}")).collect();
    let full = format!(
        "XLSX · {}",
        rust_i18n::t!("xlsxviewer.sheet_count", count = 30)
    );
    for (width, label) in [
        (500.0, full.as_str()),
        (205.0, "XLSX · 30"),
        (175.0, "XLSX"),
        (160.0, "XLSX"),
    ] {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 100.0),
            )),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| app.show_status_bar(ui));
        assert!(paints_text(&output, label), "missing {label} at {width} pt");
    }
}

#[test]
fn sheet_tab_labels_fit_between_the_canvas_and_footer() {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let mut app = ready_app();
    app.sheet_names = (1..=30).map(|i| format!("Worksheet {i}")).collect();
    let mut draw = || {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 480.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| app.show_workbook(ui))
    };
    draw();
    let output = draw();
    for name in ["Worksheet 1", "Worksheet 2"] {
        let label = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == name => {
                Some((shape.clip_rect, text.visual_bounding_rect()))
            }
            _ => None,
        });
        let (clip, bounds) = label.unwrap_or_else(|| panic!("{name} was not painted"));
        assert!(
            clip.contains_rect(bounds),
            "{name} is clipped: {bounds:?} outside {clip:?}"
        );
    }
}

#[test]
fn tab_strip_reveals_an_active_sheet_outside_the_initial_viewport() {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let mut app = ready_app();
    app.sheet_names = (1..=30).map(|i| format!("Worksheet {i}")).collect();
    app.selected_sheet = 26;
    let mut draw = || {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(380.0, 480.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| app.show_workbook(ui))
    };
    draw();
    let output = draw();
    assert!(output.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::Text(text)
            if text.galley.job.text == "Worksheet 27"
                && shape.clip_rect.contains_rect(text.visual_bounding_rect()))
    }));
}
