use super::*;
use egui::Key;

mod caret;

fn command(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
    }
}

#[test]
fn undoing_tab_restores_the_typed_prefix_and_redo_restores_the_literal_folder() {
    let mut state = editing();
    state.current_items = Arc::new(vec![FileEntry::from_path(r"C:\Folder%OS%".into(), true)]);
    state.render(vec![Event::Text(r"C:\Fo".into()), press(Key::Tab)]);
    assert_eq!(state.path_input, r"C:\Folder%OS%\");
    state.render(vec![command(Key::Z)]);
    assert_eq!(state.path_input, r"C:\Fo");
    assert_eq!(state.selection().primary.index, 5.into());
    assert_eq!(state.suggestions.len(), 1);
    state.render(vec![command(Key::Y)]);
    assert_eq!(state.path_input, r"C:\Folder%OS%\");
    assert_eq!(state.suggestions.len(), 0);
    let action = state.render(vec![press(Key::Enter)]);
    assert!(
        matches!(&action, Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: true })
        if path.as_os_str() == r"C:\Folder%OS%"),
        "{action:?}"
    );
}

#[test]
fn undoing_tab_on_an_exact_file_name_only_removes_the_explicit_choice() {
    for redo in [false, true] {
        let mut state = editing();
        state.render(vec![Event::Text(r"C:\Text.txt".into()), press(Key::Tab)]);
        assert!(state.suggestions.completed.is_some());
        state.render(vec![command(Key::Z)]);
        assert_eq!(state.path_input, r"C:\Text.txt");
        assert_eq!(state.suggestions.len(), 1);
        assert!(state.suggestions.completed.is_none());
        assert!(!state.ctx.input(|i| i.key_pressed(Key::Z)));
        let mut events = Vec::new();
        if redo {
            let mut shift_z = command(Key::Z);
            if let Event::Key { modifiers, .. } = &mut shift_z {
                modifiers.shift = true;
            }
            events.push(shift_z);
        }
        events.push(press(Key::Enter));
        let action = state.render(events);
        assert!(matches!(
            (redo, action),
            (
                true,
                Some(ToolbarAction::OpenAddressSuggestion { is_dir: false, .. })
            ) | (false, Some(ToolbarAction::CommitPathInput(_)))
        ));
    }
}

#[test]
fn redoing_manually_typed_text_after_undoing_tab_does_not_open_a_file() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Tex".into()), press(Key::Tab)]);
    state.render(vec![command(Key::Z)]);
    assert_eq!(state.path_input, r"C:\Tex");
    state.render(vec![Event::Text("t.txt".into())]);
    assert!(state.suggestions.completed.is_none());
    state.render(vec![command(Key::Z)]);
    assert_eq!(state.path_input, r"C:\Tex");
    let action = state.render(vec![command(Key::Y), press(Key::Enter)]);
    assert!(
        matches!(&action, Some(ToolbarAction::CommitPathInput(path)) if path == r"C:\Text.txt"),
        "{action:?}"
    );
}

#[test]
fn caret_movement_and_copy_after_redo_keep_the_completed_target() {
    for event in [press(Key::ArrowLeft), command(Key::A), Event::Copy] {
        let mut state = editing();
        state.render(vec![Event::Text(r"C:\Tex".into()), press(Key::Tab)]);
        state.render(vec![command(Key::Z)]);
        let action = state.render(vec![command(Key::Y), event.clone(), press(Key::Enter)]);
        assert!(
            matches!(&action, Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: false })
            if path.as_os_str() == r"C:\Text.txt"),
            "{event:?}: {action:?}"
        );
    }
}

#[test]
fn undo_after_a_pause_at_another_caret_position_keeps_the_completed_file() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Tex".into()), press(Key::Tab)]);
    state.render(vec![press(Key::ArrowLeft)]);
    let caret = state.selection();
    // Let egui save its automatic undo point at the moved caret.
    for _ in 0..65 {
        state.render(vec![]);
    }
    state.render(vec![Event::Text("2".into())]);
    state.render(vec![command(Key::Z)]);
    assert_eq!(state.path_input, r"C:\Text.txt");
    assert_eq!(state.selection(), caret);
    let action = state.render(vec![press(Key::Enter)]);
    assert!(
        matches!(&action, Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: false })
        if path.as_os_str() == r"C:\Text.txt"),
        "{action:?}"
    );
}

#[test]
fn editing_a_redone_folder_in_one_frame_keeps_the_literal_name() {
    let mut state = editing();
    let name = r"C:\Folder%OS%";
    state.current_items = Arc::new(vec![FileEntry::from_path(name.into(), true)]);
    state.render(vec![Event::Text(r"C:\Fo".into()), press(Key::Tab)]);
    state.render(vec![command(Key::Z)]);
    state.render(vec![command(Key::Y), press(Key::Backspace)]);
    state.render(vec![]);
    assert_eq!(state.path_input, name);
    assert!(state.suggestions.completed.is_none());
    assert_eq!(state.suggestions.expand_input(&state.path_input), name);
}

#[test]
fn undo_restores_the_literal_part_of_a_partially_edited_completion() {
    let mut state = editing();
    state.current_items = Arc::new(vec![FileEntry::from_path(r"C:\Folder%OS%".into(), true)]);
    state.render(vec![Event::Text(r"C:\Fo".into()), press(Key::Tab)]);
    state.render(vec![press(Key::Backspace), Event::Text("2".into())]);
    for _ in 0..65 {
        state.render(vec![]);
    }
    state.render(vec![command(Key::A), Event::Text(r"C:\Other".into())]);
    let action = state.render(vec![command(Key::Z), press(Key::Enter)]);
    let Some(ToolbarAction::CommitPathInput(path)) = action else {
        panic!("expected the edited folder name");
    };
    assert_eq!(state.suggestions.expand_input(&path), r"C:\Folder%OS%2");
}

#[test]
fn two_tabs_with_identical_text_in_the_same_folder_have_separate_edits() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Tex".into()), press(Key::Tab)]);
    state.tab_id += 1;
    state.render(vec![command(Key::Z)]);
    assert_eq!(state.path_input, r"C:\Text.txt");
    assert!(state.suggestions.completed.is_none());
    assert!(!state.suggestions.is_suggesting());
    assert!(matches!(
        state.render(vec![press(Key::Enter)]),
        Some(ToolbarAction::CommitPathInput(_))
    ));
}

#[test]
fn changing_folders_with_the_same_incomplete_text_isolates_undo() {
    let mut state = editing();
    state.render(vec![Event::Text("C:".into())]);
    state.render_at(r"D:\", vec![command(Key::Z)]);
    assert_eq!(state.path_input, "C:");
}

#[test]
fn changing_folders_with_the_same_incomplete_text_discards_queued_keys() {
    let mut state = editing();
    state.render(vec![
        Event::Text("C:".into()),
        press(Key::Tab),
        Event::Text("x".into()),
        press(Key::Enter),
    ]);
    assert!(!state.suggestions.deferred_input.is_empty());
    let action = state.render_at(r"D:\", vec![]);
    assert!(action.is_none(), "{action:?}");
    assert_eq!(state.path_input, "C:");
}

#[test]
fn undoing_typing_after_tab_recovers_the_completed_file() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Tex".into())]);
    state.render(vec![press(Key::Tab), Event::Text("2".into())]);
    assert_eq!(state.path_input, r"C:\Text.txt2");
    let action = state.render(vec![command(Key::Z), press(Key::Enter)]);
    assert!(
        matches!(&action, Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: false })
        if path.as_os_str() == r"C:\Text.txt"),
        "{action:?}"
    );
}

#[test]
fn moving_the_caret_cancels_tab_while_the_undone_prefix_is_loading() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Tex".into()), press(Key::Tab)]);
    let finish = state.suggestions.delay_listing();
    state.render(vec![
        command(Key::Z),
        press(Key::Tab),
        press(Key::ArrowLeft),
    ]);
    let caret = state.selection();
    assert_eq!(state.path_input, r"C:\Tex");
    finish();
    state.render(vec![]);
    assert_eq!(state.path_input, r"C:\Tex");
    assert_eq!(state.selection(), caret);
    assert_eq!(state.suggestions.len(), 1);
}

#[test]
fn undo_during_a_refresh_waits_for_the_exact_file_to_be_revalidated() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Tex".into()), press(Key::Tab)]);
    state.render(vec![Event::Text("2".into())]);
    let finish = state.suggestions.delay_listing();
    let action = state.render(vec![command(Key::Z), press(Key::Enter)]);
    assert!(action.is_none(), "{action:?}");
    assert!(state.ctx.text_edit_focused());
    assert!(state.suggestions.awaiting_target());
    finish();
    assert!(state.render(vec![]).is_none());
    let action = state.render(vec![press(Key::Enter)]);
    assert!(
        matches!(&action, Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: false })
        if path.as_os_str() == r"C:\Text.txt"),
        "{action:?}"
    );
}

#[test]
fn undo_cannot_restore_a_file_that_was_replaced_with_a_directory() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Tex".into()), press(Key::Tab)]);
    state.render(vec![Event::Text("2".into())]);
    state.current_items = Arc::new(vec![FileEntry::from_path(r"C:\Text.txt".into(), true)]);
    let action = state.render(vec![command(Key::Z), press(Key::Enter)]);
    assert!(action.is_none(), "{action:?}");
    assert_eq!(state.path_input, r"C:\Text.txt");
    assert!(state.suggestions.completed.is_none());
    assert!(state.ctx.text_edit_focused());
}

#[test]
fn undo_can_go_past_a_completion_that_failed_revalidation() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Tex".into()), press(Key::Tab)]);
    state.render(vec![Event::Text("2".into())]);
    state.current_items = Arc::default();
    state.render(vec![command(Key::Z)]);
    assert_eq!(state.path_input, r"C:\Text.txt");
    assert!(state.suggestions.completed.is_none());
    state.render(vec![command(Key::Z)]);
    assert_eq!(state.path_input, r"C:\Tex");
    let action = state.render(vec![command(Key::Y), press(Key::Enter)]);
    assert!(action.is_none(), "{action:?}");
    assert!(state.ctx.text_edit_focused());
}

#[test]
fn undo_back_to_manually_entered_text_does_not_select_a_later_completion() {
    let mut state = editing();
    state.path_input = r"C:\Text.txt".into();
    state.render(vec![]);
    state.render(vec![
        command(Key::A),
        Event::Text(r"C:\Tex".into()),
        press(Key::Tab),
    ]);
    state.render(vec![command(Key::Z)]);
    assert_eq!(state.path_input, r"C:\Tex");
    let action = state.render(vec![command(Key::Z), press(Key::Enter)]);
    assert!(
        matches!(&action, Some(ToolbarAction::CommitPathInput(path))
        if path == r"C:\Text.txt"),
        "{action:?}"
    );
}

#[test]
fn undo_to_the_original_directory_restores_literal_percent_signs() {
    let mut state = editing();
    let current = r"C:\Folder%OS%";
    state.path_input = current.into();
    state.render_at(current, vec![command(Key::A), Event::Text("other".into())]);
    let action = state.render_at(current, vec![command(Key::Z), press(Key::Enter)]);
    let Some(ToolbarAction::CommitPathInput(path)) = action else {
        panic!("expected the displayed directory");
    };
    assert_eq!(state.suggestions.expand_input(&path), current);
}

#[test]
fn a_new_folder_with_the_same_address_does_not_inherit_deferred_typing() {
    let mut state = editing();
    let current = r"C:\Folder\";
    state.render(vec![
        Event::Text(current.into()),
        press(Key::Tab),
        Event::Text("Te".into()),
        press(Key::Enter),
    ]);
    assert!(!state.suggestions.deferred_input.is_empty());
    assert_eq!(state.path_input, current);
    let action = state.render_at(current, vec![]);
    assert!(action.is_none(), "{action:?}");
    assert_eq!(state.path_input, current);
}

#[test]
fn navigation_does_not_leave_the_previous_caret_inside_the_new_address() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Te".into())]);
    let current = r"D:\Folder\Árvore";
    state.path_input = current.into();
    state.render_at(current, vec![Event::Text("2".into())]);
    assert_eq!(state.path_input, format!("{current}2"));
}

#[test]
fn undo_after_navigation_cannot_restore_an_address_from_another_tab() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Te".into()), press(Key::Tab)]);
    let current = r"D:\Folder";
    state.path_input = current.into();
    state.render_at(current, vec![command(Key::Z)]);
    assert_eq!(state.path_input, current);
    assert!(!state.suggestions.is_suggesting());
}
