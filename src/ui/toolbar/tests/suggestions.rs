use super::*;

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

fn click_popup_row(state: &mut ToolbarTestState, text: &str) -> Option<ToolbarAction> {
    state.render(Vec::new());
    let pos = state
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(row) if row.galley.text() == text => {
                Some(row.pos + row.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("row should be visible in the popup");
    state.render(vec![Event::PointerMoved(pos)]);
    let button = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    assert!(state.render(vec![button(true)]).is_none());
    state.render(vec![button(false)])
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
    state.render(vec![press(egui::Key::ArrowDown)]);
    state.render(vec![press(egui::Key::ArrowUp)]);
    state.render(Vec::new());
    assert_eq!(state.suggestions.selected, Some(29));
    assert!(state.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::Text(row)
            if row.galley.text() == "Folder30"
                && shape.clip_rect.contains(row.pos + row.galley.size() * 0.5))
    }));
}
