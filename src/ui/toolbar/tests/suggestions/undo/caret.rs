use super::*;

fn completed_file() -> ToolbarTestState {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Tex".into()), press(Key::Tab)]);
    assert_eq!(state.path_input, r"C:\Text.txt");
    state
}

#[test]
fn undo_skips_caret_movements_and_selection_changes_after_tab() {
    for pause in [false, true] {
        let mut state = completed_file();
        state.render(vec![press(Key::ArrowLeft)]);
        if pause {
            for _ in 0..65 {
                state.render(vec![]);
            }
        }
        state.render(vec![command(Key::A), command(Key::Z)]);
        assert_eq!(state.path_input, r"C:\Tex");
        assert_eq!(state.suggestions.len(), 1);
        assert_eq!(state.selection().primary.index, 6.into());
    }
}

#[test]
fn selecting_or_moving_after_undo_does_not_discard_redo() {
    for event in [press(Key::ArrowLeft), command(Key::A)] {
        let mut state = completed_file();
        state.render(vec![command(Key::Z)]);
        state.render(vec![event, Event::Copy]);
        let action = state.render(vec![command(Key::Y), press(Key::Enter)]);
        assert!(
            matches!(&action, Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: false })
                if path.as_os_str() == r"C:\Text.txt"),
            "{action:?}"
        );
    }
}

#[test]
fn undo_restores_the_caret_where_typing_started_without_a_pause() {
    let mut state = completed_file();
    state.render(vec![press(Key::ArrowLeft)]);
    let before_typing = state.selection();
    state.render(vec![Event::Text("2".into())]);
    state.render(vec![command(Key::Z)]);
    assert_eq!(state.path_input, r"C:\Text.txt");
    assert_eq!(state.selection(), before_typing);
    state.render(vec![command(Key::Z)]);
    assert_eq!(state.path_input, r"C:\Tex");
    state.render(vec![command(Key::Y)]);
    assert_eq!(state.selection(), before_typing);
    state.render(vec![command(Key::Y)]);
    assert_eq!(state.path_input, r"C:\Text.tx2t");
}

#[test]
fn deleting_nothing_preserves_the_completion() {
    for events in [
        vec![press(Key::Delete)],
        vec![press(Key::Home), press(Key::Backspace)],
    ] {
        let mut state = completed_file();
        state.render(events);
        let action = state.render(vec![press(Key::Enter)]);
        assert!(
            matches!(&action, Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: false })
                if path.as_os_str() == r"C:\Text.txt"),
            "{action:?}"
        );
    }
}

#[test]
fn replacing_a_completion_with_identical_pasted_text_is_a_manual_edit() {
    let mut state = completed_file();
    let action = state.render(vec![
        command(Key::A),
        Event::Paste(r"C:\Text.txt".into()),
        press(Key::Enter),
    ]);
    assert!(matches!(action, Some(ToolbarAction::CommitPathInput(_))));
}
