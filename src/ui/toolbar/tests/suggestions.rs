use super::*;

mod input;
mod pointer;
mod refresh;
mod undo;

fn editing() -> ToolbarTestState {
    let mut state = ToolbarTestState {
        path_input: r"C:\".into(),
        is_editing_path: true,
        address_bar_focus_request: true,
        show_address_history_menu: true,
        current_items: Arc::new(vec![
            FileEntry::from_path(r"C:\Text.txt".into(), false),
            FileEntry::from_path(r"C:\Test".into(), true),
            FileEntry::from_path(r"C:\Tools".into(), true),
            FileEntry::from_path(r"C:\Other".into(), true),
        ]),
        ..Default::default()
    };
    state.render(Vec::new());
    state
}

fn press(key: egui::Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn typing_replaces_history_and_refines_only_the_prefix() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\t".into())]);
    assert!(!state.show_address_history_menu);
    assert_eq!(state.suggestions.len(), 3);
    assert_eq!(state.suggestions.get(0).name, "Test");
    assert_eq!(state.suggestions.get(1).name, "Tools");
    assert_eq!(state.suggestions.get(2).name, "Text.txt");
    state.render(vec![press(egui::Key::ArrowDown)]);
    assert_eq!(state.suggestions.selected, Some(0));
    state.render(vec![Event::Text("e".into())]);
    assert_eq!(state.suggestions.selected, None);
    assert_eq!(state.suggestions.len(), 2);
    state.render(vec![Event::Text("z".into())]);
    assert_eq!(state.suggestions.len(), 0);
    state.render(vec![press(egui::Key::Backspace)]);
    assert_eq!(state.suggestions.len(), 2);
    state.render(vec![press(egui::Key::Backspace)]);
    assert_eq!(state.suggestions.len(), 3);
}

#[test]
fn arrows_keep_the_text_and_enter_opens_only_the_selected_suggestion() {
    let mut state = editing();
    state.render(vec![Event::Paste(r"C:\Te".into())]);
    state.render(vec![press(egui::Key::ArrowDown)]);
    state.render(vec![press(egui::Key::ArrowDown)]);
    assert_eq!(state.path_input, r"C:\Te");
    let action = state.render(vec![press(egui::Key::Enter)]);
    assert!(
        matches!(action, Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: false })
        if path == std::path::Path::new(r"C:\Text.txt"))
    );
    assert!(!state.ctx.input(|i| i.key_pressed(egui::Key::Enter)));
}

#[test]
fn tab_completes_a_directory_and_keeps_the_caret_at_the_end() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\t".into())]);
    state.render(vec![press(egui::Key::ArrowDown)]);
    state.render(vec![press(egui::Key::ArrowDown)]);
    assert!(state.render(vec![press(egui::Key::Tab)]).is_none());
    assert_eq!(state.path_input, r"C:\Tools\");
    assert!(state.selection().is_empty());
    assert_eq!(
        state.selection().primary.index,
        state.path_input.chars().count().into()
    );
    assert_eq!(state.suggestions.len(), 0);
}

#[test]
fn tab_completes_a_file_without_opening_until_enter() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Tex".into())]);
    assert!(state.render(vec![press(egui::Key::Tab)]).is_none());
    assert_eq!(state.path_input, r"C:\Text.txt");
    assert!(matches!(state.render(vec![press(egui::Key::Enter)]),
        Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: false })
            if path == std::path::Path::new(r"C:\Text.txt")));
}

#[test]
fn escape_dismisses_suggestions_before_cancelling_the_edit() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Te".into())]);
    assert!(state.render(vec![press(egui::Key::Escape)]).is_none());
    assert_eq!(state.path_input, r"C:\Te");
    assert_eq!(state.suggestions.len(), 0);
    assert!(state.ctx.memory(|m| m.focused().is_some()));
    assert!(matches!(
        state.render(vec![press(egui::Key::Escape)]),
        Some(ToolbarAction::CancelPathInput)
    ));
}

#[test]
fn enter_without_an_explicit_selection_keeps_the_typed_destination() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Te".into())]);
    assert!(matches!(state.render(vec![press(egui::Key::Enter)]),
        Some(ToolbarAction::CommitPathInput(path)) if path == r"C:\Te"));
}

fn visible_row(state: &ToolbarTestState, text: &str) -> Option<Pos2> {
    state.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(row) if row.galley.text() == text => {
            let center = row.pos + row.galley.size() * 0.5;
            shape.clip_rect.contains(center).then_some(center)
        }
        _ => None,
    })
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn press_popup_row(state: &mut ToolbarTestState, text: &str) -> Pos2 {
    state.render(Vec::new());
    let pos = visible_row(state, text).expect("row should be visible in the popup");
    state.render(vec![Event::PointerMoved(pos)]);
    assert!(state.render(vec![button(pos, true)]).is_none());
    pos
}

fn click_popup_row(state: &mut ToolbarTestState, text: &str) -> Option<ToolbarAction> {
    let pos = press_popup_row(state, text);
    state.render(vec![button(pos, false)])
}

#[test]
fn popup_grows_again_when_the_prefix_matches_more_items() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Tex".into())]);
    state.render(vec![]);
    assert!(visible_row(&state, "Text.txt").is_some());
    state.render(vec![
        press(egui::Key::Backspace),
        press(egui::Key::Backspace),
    ]);
    state.render(vec![]);
    assert_eq!(state.suggestions.len(), 3);
    for name in ["Test", "Tools", "Text.txt"] {
        assert!(visible_row(&state, name).is_some(), "{name} is clipped");
    }
    assert!(matches!(click_popup_row(&mut state, "Text.txt"),
        Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: false })
            if path == std::path::Path::new(r"C:\Text.txt")));
}

#[test]
fn releasing_on_a_replacement_row_does_not_open_it() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\T".into())]);
    let pos = press_popup_row(&mut state, "Test");
    let action = state.render(vec![Event::Text("o".into()), button(pos, false)]);
    assert_eq!(state.suggestions.get(0).name, "Tools");
    assert!(action.is_none());
    assert!(state.ctx.text_edit_focused());
}

#[test]
fn moving_back_over_a_row_after_releasing_outside_does_not_open_it() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\T".into())]);
    let row = press_popup_row(&mut state, "Test");
    let other = visible_row(&state, "Tools").unwrap();
    let action = state.render(vec![button(other, false), Event::PointerMoved(row)]);
    assert!(action.is_none(), "{action:?}");
    assert!(state.ctx.text_edit_focused());
}

#[test]
fn enter_after_clicking_the_search_field_cannot_open_the_address_selection() {
    for released in [true, false] {
        let mut state = editing();
        state.search_query = "query".into();
        state.render(vec![Event::Text(r"C:\Te".into())]);
        state.render(vec![press(egui::Key::ArrowDown)]);
        let pos = visible_row(&state, "query").unwrap();
        state.render(vec![Event::PointerMoved(pos)]);
        let mut events = vec![button(pos, true)];
        if released {
            events.push(button(pos, false));
        }
        events.push(press(egui::Key::Enter));
        let action = state.render(events);
        assert!(
            matches!(action, Some(ToolbarAction::SubmitSearch)),
            "released={released}: {action:?}"
        );
        assert_eq!(state.search_query, "query");
        assert!(!state.ctx.input(|i| i.key_pressed(egui::Key::Enter)));
    }
}

#[test]
fn tab_uses_the_prefix_typed_earlier_in_the_same_frame() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\T".into())]);
    state.render(vec![Event::Text("o".into()), press(egui::Key::Tab)]);
    assert_eq!(state.path_input, r"C:\Tools\");
    assert_eq!(
        state.selection().primary.index,
        state.path_input.chars().count().into()
    );
}

#[test]
fn tab_during_a_folder_read_keeps_focus_and_completes_when_ready() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\To".into())]);
    let finish = state.suggestions.delay_listing();
    let action = state.render(vec![press(egui::Key::Tab)]);
    assert!(action.is_none(), "{action:?}");
    assert!(state.ctx.text_edit_focused());
    assert_eq!(state.path_input, r"C:\To");
    finish();
    assert!(state.render(vec![]).is_none());
    assert_eq!(state.path_input, r"C:\Tools\");
    assert!(state.ctx.text_edit_focused());
}

#[test]
fn typing_a_new_prefix_cancels_a_pending_tab() {
    for same_frame in [false, true] {
        let mut state = editing();
        state.render(vec![Event::Text(r"C:\T".into())]);
        let finish = state.suggestions.delay_listing();
        state.render(vec![press(egui::Key::Tab)]);
        let mut events = vec![Event::Text("e".into())];
        if !same_frame {
            state.render(std::mem::take(&mut events));
        }
        finish();
        assert!(state.render(events).is_none());
        assert_eq!(state.path_input, r"C:\Te");
        assert_eq!(state.suggestions.len(), 2);
    }
}

#[test]
fn interleaved_typing_and_tab_resume_at_the_completed_caret() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Te".into())]);
    state.render(vec![
        Event::Text("x".into()),
        press(egui::Key::Tab),
        Event::Text("2".into()),
    ]);
    state.render(vec![]);
    assert_eq!(state.path_input, r"C:\Text.txt2");
    assert!(state.suggestions.completed.is_none());
}

#[test]
fn repeated_arrows_and_enter_follow_the_new_prefix_in_event_order() {
    let mut state = editing();
    let action = state.render(vec![
        Event::Paste(r"C:\Te".into()),
        press(egui::Key::ArrowDown),
        press(egui::Key::ArrowDown),
        press(egui::Key::Enter),
    ]);
    assert!(
        matches!(action, Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: false })
        if path == std::path::Path::new(r"C:\Text.txt"))
    );
}

#[test]
fn tab_uses_the_latest_folder_contents_while_editing() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Te".into())]);
    state.render(vec![press(egui::Key::ArrowDown)]);
    state.current_items = Arc::new(vec![FileEntry::from_path(r"C:\Template".into(), true)]);
    state.items_revision += 1;
    state.render(vec![press(egui::Key::Tab)]);
    assert_eq!(state.path_input, r"C:\Template\");
}

#[test]
fn a_new_match_before_the_selection_does_not_change_the_enter_target() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\T".into())]);
    state.render(vec![
        press(egui::Key::ArrowDown),
        press(egui::Key::ArrowDown),
    ]);
    Arc::make_mut(&mut state.current_items).push(FileEntry::from_path(r"C:\Table".into(), true));
    state.items_revision += 1;
    state.render(vec![]);
    assert_eq!(state.suggestions.selected, Some(2));
    assert!(matches!(state.render(vec![press(egui::Key::Enter)]),
        Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: true })
            if path == std::path::Path::new(r"C:\Tools")));
}

#[test]
fn enter_after_tab_does_not_open_a_file_removed_from_the_listing() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Tex".into()), press(egui::Key::Tab)]);
    assert_eq!(state.path_input, r"C:\Text.txt");
    state.current_items = Arc::default();
    state.items_revision += 1;
    assert!(state.render(vec![press(egui::Key::Enter)]).is_none());
    assert!(state.ctx.text_edit_focused());
    assert!(matches!(state.render(vec![press(egui::Key::Enter)]),
        Some(ToolbarAction::CommitPathInput(path)) if path == r"C:\Text.txt"));
}

#[test]
fn clicking_a_folder_does_not_cancel_the_edit_on_pointer_down() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Te".into())]);
    let action = click_popup_row(&mut state, "Test");
    assert!(
        matches!(action, Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: true })
        if path == std::path::Path::new(r"C:\Test"))
    );
}

#[test]
fn clicking_a_recent_path_still_uses_history() {
    let mut state = editing();
    let action = click_popup_row(&mut state, "Folder");
    assert!(matches!(action,
        Some(ToolbarAction::SelectAddressHistoryPath(path)) if path == r"C:\Folder"));
}

#[test]
fn external_address_change_invalidates_selection_and_tab_completion() {
    for key in [egui::Key::ArrowDown, egui::Key::Tab] {
        let mut state = editing();
        state.render(vec![Event::Text(r"C:\Tex".into())]);
        state.render(vec![press(key)]);
        state.path_input = r"D:\".into();
        assert!(matches!(state.render(vec![press(egui::Key::Enter)]),
            Some(ToolbarAction::CommitPathInput(path)) if path == r"D:\"));
    }
}

#[test]
fn up_from_the_first_row_reveals_the_last_match_in_a_long_list() {
    let mut state = editing();
    state.current_items = Arc::new(
        (1..=30)
            .map(|i| FileEntry::from_path(format!(r"C:\Folder{i}").into(), true))
            .collect(),
    );
    state.render(vec![Event::Text(r"C:\Fo".into())]);
    state.render(vec![]);
    assert!(visible_row(&state, "Folder8").is_some());
    assert!(visible_row(&state, "Folder9").is_none());
    state.render(vec![press(egui::Key::ArrowDown)]);
    state.render(vec![press(egui::Key::ArrowUp)]);
    state.render(Vec::new());
    assert_eq!(state.suggestions.selected, Some(29));
    assert!(visible_row(&state, "Folder30").is_some());
}
