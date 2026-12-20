use super::*;

#[test]
fn plain_text_search_keeps_source_characters_and_line_navigation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sample.txt");
    std::fs::write(&path, "First\n**Second**\n**Third**").unwrap();
    let mut app = TextViewerApp::new(path, false).unwrap();
    app.toggle_search();
    app.search.query = "**".to_owned();
    app.execute_search();
    assert_eq!(app.search.occurrences.len(), 4);
    assert_eq!(app.scroll_to_line, Some(1));
    app.previous_search_match();
    assert_eq!(app.scroll_to_line, Some(2));
    assert!(!app.shows_formatted_markdown());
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

fn search_frame(
    ctx: &egui::Context,
    app: &mut TextViewerApp,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) {
    use eframe::App as _;
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    app.raw_input_hook(ctx, &mut input);
    let _ = ctx.run_ui(input, |ui| {
        app.handle_search_shortcuts(ui.ctx());
        app.handle_keyboard(ui.ctx());
        let area = egui::CentralPanel::default().show(ui, |ui| app.show_content(ui));
        app.show_search_panel(ui.ctx(), area.response.rect);
        assert!(app.shows_formatted_markdown());
    });
}

#[test]
fn ctrl_f_and_enter_find_formatted_text_without_covering_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sample.md");
    std::fs::write(
        &path,
        "| First column with some text | **Target** [link](https://example.org) |\n|---|---|\n",
    )
    .unwrap();
    let mut app = TextViewerApp::new(path, false).unwrap();
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::init_workers::font_definitions_with_embedded_icons());
    ctx.options_mut(|options| options.warn_on_id_clash = true);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(520.0, 240.0));
    let mut frame = |modifiers, events| {
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                modifiers,
                events,
                ..Default::default()
            },
            |ui| {
                app.handle_search_shortcuts(ui.ctx());
                app.handle_keyboard(ui.ctx());
                egui::CentralPanel::default().show(ui, |ui| app.show_content(ui));
                app.show_search_panel(ui.ctx(), screen);
                assert!(app.shows_formatted_markdown());
            },
        );
        assert!(!output.shapes.iter().any(|entry| {
            matches!(&entry.shape, egui::Shape::Text(text) if text.galley.text().contains("Grid ID"))
        }));
    };
    let ctrl = egui::Modifiers::CTRL;
    let none = egui::Modifiers::NONE;
    frame(none, vec![]);
    frame(ctrl, vec![key(egui::Key::F, ctrl)]);
    frame(none, vec![]);
    frame(none, vec![egui::Event::Text("target link".to_owned())]);
    frame(none, vec![key(egui::Key::Enter, none)]);
    frame(none, vec![]);
    frame(none, vec![]);
    assert_eq!(app.search.occurrences.len(), 1);
    let hit = app.search.visible_markdown_match.unwrap();
    let panel = ctx.memory(|m| m.area_rect(egui::Id::new("text_search_panel")).unwrap());
    assert!(!hit.intersects(panel), "{hit:?} {panel:?}");
}

#[test]
fn search_accepts_text_in_the_ctrl_f_frame_and_uses_shift_at_enter() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sample.md");
    std::fs::write(&path, "First **hit**\n\nSecond hit\n\nLast hit").unwrap();
    let mut app = TextViewerApp::new(path, false).unwrap();
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::init_workers::font_definitions_with_embedded_icons());
    let frame = |app: &mut TextViewerApp, events| {
        search_frame(&ctx, app, egui::vec2(520.0, 240.0), events);
    };
    let ctrl = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
    let open = key(egui::Key::F, ctrl);
    frame(&mut app, vec![open, egui::Event::Text("hi".to_owned())]);
    assert_eq!(app.search.query, "hi");
    // AltGr can generate Ctrl+Alt. Modified Enter must leave the query
    // editable until the user explicitly submits it.
    let alt_gr = ctrl | egui::Modifiers::ALT;
    frame(&mut app, vec![key(egui::Key::F, alt_gr)]);
    for modifier in [egui::Modifiers::ALT, egui::Modifiers::CTRL] {
        frame(&mut app, vec![key(egui::Key::Enter, modifier)]);
        assert!(app.search.submitted_query.is_empty());
    }
    frame(&mut app, vec![egui::Event::Text("t".to_owned())]);
    assert_eq!(app.search.query, "hit");
    frame(&mut app, vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
    assert_eq!(app.search.occurrences.len(), 3);
    for previous in [2, 1, 0] {
        frame(&mut app, vec![]);
        frame(
            &mut app,
            vec![key(egui::Key::Enter, egui::Modifiers::SHIFT)],
        );
        assert_eq!(app.search.current, previous);
    }
}

#[test]
fn search_controls_fit_inside_a_narrow_reading_area() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sample.md");
    std::fs::write(&path, "**Target**").unwrap();
    let mut app = TextViewerApp::new(path, false).unwrap();
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::init_workers::font_definitions_with_embedded_icons());
    app.toggle_search();
    for (width, query) in [(520.0, "Target"), (320.0, "Target"), (320.0, "Absent")] {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 240.0));
        app.search.query = query.to_owned();
        app.execute_search();
        for _ in 0..3 {
            search_frame(&ctx, &mut app, screen.size(), vec![]);
        }
        let panel = ctx.memory(|m| m.area_rect(egui::Id::new("text_search_panel")).unwrap());
        assert!(screen.contains_rect(panel), "{screen:?} {panel:?}");
    }
}

#[test]
fn resizing_keeps_the_result_clear_of_the_panel_and_respects_manual_scroll() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sample.md");
    let filler = "Paragraph.\n\n".repeat(80);
    std::fs::write(
        &path,
        format!("Start\n\n{filler}Some words before **Target**\n\n{filler}"),
    )
    .unwrap();
    let mut app = TextViewerApp::new(path, false).unwrap();
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::init_workers::font_definitions_with_embedded_icons());
    app.toggle_search();
    let query = egui::Event::Text("Target".into());
    let enter = key(egui::Key::Enter, egui::Modifiers::NONE);
    search_frame(&ctx, &mut app, egui::vec2(330.0, 640.0), vec![query, enter]);
    for height in [640.0, 220.0, 130.0] {
        for _ in 0..3 {
            search_frame(&ctx, &mut app, egui::vec2(330.0, height), vec![]);
        }
        let hit = app.search.visible_markdown_match.unwrap();
        let panel = ctx.memory(|m| m.area_rect(egui::Id::new("text_search_panel")).unwrap());
        assert!(!hit.intersects(panel), "{hit:?} {panel:?}");
        assert!(app.markdown_document.rendered_blocks.len() < 40);
    }
    let home = key(egui::Key::Home, egui::Modifiers::CTRL);
    search_frame(&ctx, &mut app, egui::vec2(330.0, 130.0), vec![home]);
    for width in [330.0, 540.0] {
        for _ in 0..3 {
            search_frame(&ctx, &mut app, egui::vec2(width, 220.0), vec![]);
        }
        assert_eq!(app.markdown_document.rendered_blocks.start, 0);
        assert!(app.search.visible_markdown_match.is_none());
    }
}

#[test]
fn short_markdown_can_scroll_a_match_above_the_search_panel() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sample.md");
    std::fs::write(&path, "First\n\nSecond\n\nSome words before **Target**").unwrap();
    let mut app = TextViewerApp::new(path, false).unwrap();
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::init_workers::font_definitions_with_embedded_icons());
    app.toggle_search();
    app.search.query = "Target".into();
    app.execute_search();
    for _ in 0..5 {
        search_frame(&ctx, &mut app, egui::vec2(330.0, 130.0), vec![]);
    }
    let hit = app.search.visible_markdown_match.unwrap();
    let panel = ctx.memory(|m| m.area_rect(egui::Id::new("text_search_panel")).unwrap());
    assert!(!hit.intersects(panel), "{hit:?} {panel:?}");
}

#[test]
fn navigation_stops_pending_wheel_motion_until_the_next_wheel_event() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sample.md");
    let filler = "Paragraph.\n\n".repeat(80);
    std::fs::write(
        &path,
        format!("**Target**\n\n{filler}**Target**\n\n{filler}"),
    )
    .unwrap();
    let mut app = TextViewerApp::new(path, false).unwrap();
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::init_workers::font_definitions_with_embedded_icons());
    let frame = |app: &mut TextViewerApp, events| {
        search_frame(&ctx, app, egui::vec2(520.0, 240.0), events);
    };
    let wheel = |dy| {
        vec![
            egui::Event::PointerMoved(egui::pos2(40.0, 120.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Move,
                delta: egui::vec2(0.0, dy),
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    app.toggle_search();
    let query = egui::Event::Text("Target".into());
    let enter = key(egui::Key::Enter, egui::Modifiers::NONE);
    frame(&mut app, vec![query, enter]);
    frame(&mut app, vec![]);
    frame(&mut app, wheel(-480.0));
    frame(&mut app, vec![key(egui::Key::F3, egui::Modifiers::NONE)]);
    assert_eq!(app.search.current, 1);
    frame(&mut app, vec![]);
    let hit = app.search.visible_markdown_match.unwrap();
    frame(&mut app, wheel(60.0));
    frame(&mut app, vec![]);
    assert!(app.search.visible_markdown_match.unwrap().top() > hit.top());
    let mut events = wheel(-480.0);
    events.push(key(egui::Key::Home, egui::Modifiers::CTRL));
    frame(&mut app, events);
    for _ in 0..5 {
        frame(&mut app, vec![]);
        assert_eq!(app.markdown_document.rendered_blocks.start, 0);
    }
    frame(&mut app, wheel(-480.0));
    frame(&mut app, vec![]);
    assert!(app.markdown_document.rendered_blocks.start > 0);
}

#[test]
fn search_state_submits_once_and_wraps_navigation() {
    let content = "banana";
    let offsets = super::super::build_line_offsets(content);
    let mut state = TextSearchState {
        query: "ana".to_owned(),
        ..Default::default()
    };

    assert_eq!(state.occurrences.len(), 0);
    assert_eq!(state.submit(content, &offsets), Some(1));
    assert_eq!(state.next_offset(), Some(3));
    assert_eq!(state.next_offset(), Some(1));
    assert_eq!(state.previous_offset(), Some(3));
}

#[test]
fn highlighted_ranges_prioritize_the_current_overlapping_match() {
    let occurrences = find_occurrences("banana", &[0], "ana");
    let job = highlighted_line_job(
        LineMatchSearch {
            line: "banana",
            line_start: 0,
            occurrences: &occurrences,
            match_range: 0..2,
            current: 1,
        },
        14.0,
        egui::Color32::WHITE,
    );

    assert_eq!(job.text, "banana");
    assert_eq!(job.sections.len(), 3);
    assert_eq!(
        job.sections[0].format.background,
        egui::Color32::TRANSPARENT
    );
    assert_eq!(
        job.sections[1].format.background,
        egui::Color32::from_rgba_unmultiplied(70, 170, 255, 48)
    );
    assert_eq!(
        job.sections[2].format.background,
        egui::Color32::from_rgba_unmultiplied(255, 190, 40, 72)
    );
}

#[test]
fn syntax_colors_and_search_backgrounds_are_composed() {
    let line = "let needle = 42;";
    let occurrences = find_occurrences(line, &[0], "needle");
    let syntax_job = crate::ui::preview_panel::text_syntax::build_highlight_job(
        std::path::Path::new("source.rs"),
        line,
        true,
    )
    .unwrap();
    let syntax_line =
        crate::ui::preview_panel::text_syntax::slice_layout_job(&syntax_job, 0..line.len())
            .unwrap();
    let mut job = highlighted_line_job(
        LineMatchSearch {
            line,
            line_start: 0,
            occurrences: &occurrences,
            match_range: 0..1,
            current: 0,
        },
        14.0,
        egui::Color32::WHITE,
    );
    crate::ui::preview_panel::text_syntax::apply_syntax_colors(&mut job, &syntax_line);

    assert_eq!(job.text, line);
    assert!(job.sections.iter().any(|section| {
        section.format.background == egui::Color32::from_rgba_unmultiplied(255, 190, 40, 72)
    }));
    assert!(job
        .sections
        .iter()
        .any(|section| { section.byte_range.start.0 <= 4 && section.byte_range.end.0 >= 10 }));
    let mut colors = Vec::new();
    for section in &job.sections {
        if !colors.contains(&section.format.color) {
            colors.push(section.format.color);
        }
    }
    assert!(colors.len() > 1);
}

#[test]
fn coalesces_dense_match_highlights() {
    let occurrences = find_occurrences("aaaa", &[0], "a");
    let job = highlighted_line_job(
        LineMatchSearch {
            line: "aaaa",
            line_start: 0,
            occurrences: &occurrences,
            match_range: 0..4,
            current: 2,
        },
        14.0,
        egui::Color32::WHITE,
    );

    assert_eq!(job.sections.len(), 3);
    assert_eq!(job.text, "aaaa");
}

#[test]
fn view_can_keep_search_state_separate_from_query_editing() {
    let mut state = TextSearchState {
        query: "needle".to_owned(),
        ..Default::default()
    };
    state.clear_results();

    assert_eq!(state.query, "needle");
    assert!(state.submitted_query.is_empty());
    assert_eq!(state.occurrences.len(), 0);
}
