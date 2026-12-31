use super::*;

#[test]
fn local_search_keeps_focus_across_caption_overflow_and_tab_orientation_changes() {
    let _guard = crate::ui::tab_bar::CAPTION_TEST.lock();
    let mut state = ToolbarTestState::default();
    focus_local_search(&state.ctx);
    state.render(vec![Event::Text("a".into())]);
    let focused = state.ctx.memory(|m| m.focused()).unwrap();
    for (vertical, integrated, width) in [
        (true, false, 1440.),
        (true, true, 800.),
        (false, true, 400.),
        (false, false, 800.),
    ] {
        state.vertical = vertical;
        state.integrated = integrated;
        state.width = width;
        state.render(vec![Event::Text("b".into())]);
        assert!(state.ctx.memory(|m| m.has_focus(focused)));
    }
    assert_eq!(state.search_query, "abbbb");
}

#[test]
fn enter_batched_with_the_first_letter_does_not_reach_the_file_list() {
    let mut state = ToolbarTestState::default();
    state
        .ctx
        .on_begin_pass("folder typing", Arc::new(|ui| focus_local_search(ui.ctx())));
    let action = state.render(vec![Event::Text("a".into()), press(egui::Key::Enter)]);
    assert!(matches!(action, Some(ToolbarAction::Search(q)) if q == "a"));
    assert!(!state.ctx.input(|input| input.key_pressed(egui::Key::Enter)));
}

#[test]
fn folder_typing_reaches_the_search_editor_once_and_continues_at_the_end() {
    let mut state = ToolbarTestState::default();
    state.render(vec![Event::Text("a".into())]);
    assert!(state.search_query.is_empty());

    focus_local_search(&state.ctx);
    let action = state.render(vec![
        Event::Text("Á".into()),
        Event::Text("bcd".into()),
        press(egui::Key::Backspace),
    ]);
    assert!(matches!(action, Some(ToolbarAction::Search(q)) if q == "Ábc"));
    assert!(state.ctx.text_edit_focused());
    state.render(vec![Event::Text(" 1".into())]);
    assert_eq!(state.search_query, "Ábc 1");

    state.render(vec![press(egui::Key::Home)]);
    assert_eq!(state.selection().primary.index, 0.into());
    let id = state.ctx.memory(|memory| memory.focused()).unwrap();
    state.ctx.memory_mut(|memory| memory.surrender_focus(id));
    state.render(Vec::new());
    focus_local_search(&state.ctx);
    let action = state.render(vec![Event::Ime(egui::ImeEvent::Commit("字".into()))]);
    assert!(matches!(action, Some(ToolbarAction::Search(q)) if q == "Ábc 1字"));
    let action = state.render(vec![press(egui::Key::Escape)]);
    assert!(matches!(action, Some(ToolbarAction::Search(q)) if q.is_empty()));
    assert!(state.search_query.is_empty());
}

#[test]
fn subfolder_toggle_stays_inside_search_and_clear_has_its_own_target() {
    for width in [420.0, 1000.0] {
        let mut state = ToolbarTestState {
            width,
            include_subfolders: true,
            ..Default::default()
        };
        state.render(Vec::new());
        let field = state.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Rect(r) if r.rect.height() == INPUT_HEIGHT => Some(r.rect),
            _ => None,
        });
        let field = field.expect("search field");
        let toggle = state.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Rect(r)
                if field.shrink(1.0).contains_rect(r.rect)
                    && r.rect.width() == r.rect.height()
                    && r.stroke.width > 0.0 =>
            {
                Some(r.rect)
            }
            _ => None,
        });
        let toggle = toggle.expect("active folder button inside the field");
        assert!(matches!(
            click(&mut state, toggle.center()),
            Some(ToolbarAction::ToggleSearchSubfolders)
        ));
        state.include_subfolders = false;
        assert!(state.ctx.text_edit_focused());
        let query = "text".repeat(30);
        state.render(vec![Event::Text(query.clone())]);
        state.render(Vec::new());
        assert!(matches!(
            click(&mut state, toggle.center()),
            Some(ToolbarAction::ToggleSearchSubfolders)
        ));
        assert_eq!(state.search_query, query);
        let clear = state.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::LineSegment { points, .. }
                if field.contains(points[0]) && points[1] - points[0] == Vec2::splat(8.0) =>
            {
                Some(points[0] + Vec2::splat(4.0))
            }
            _ => None,
        });
        let clear = clear.expect("clear button inside the field");
        assert!(clear.x < toggle.left());
        assert!(matches!(
            click(&mut state, clear),
            Some(ToolbarAction::Search(q)) if q.is_empty()
        ));
        assert!(state.search_query.is_empty());
    }
}
