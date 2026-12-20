use super::*;

#[test]
fn tab_on_the_initial_drive_root_keeps_the_editor_ready_for_typing() {
    let mut state = editing();
    assert!(state.render(vec![press(egui::Key::Tab)]).is_none());
    assert!(state.render(vec![]).is_none());
    assert!(state.ctx.text_edit_focused());
    assert_eq!(state.path_input, r"C:\");
    assert_eq!(state.suggestions.len(), 0);
}

#[test]
fn navigation_replaces_an_incomplete_edit_and_its_deferred_events() {
    let mut state = editing();
    state.render(vec![
        Event::Text("C:".into()),
        press(egui::Key::Tab),
        Event::Text(r"\Te".into()),
        press(egui::Key::Enter),
    ]);
    assert_eq!(state.path_input, "C:");
    assert!(!state.suggestions.deferred_input.is_empty());
    state.path_input = r"D:\".into();
    let action = state.render_at(r"D:\", vec![]);
    assert!(action.is_none(), "{action:?}");
    assert_eq!(state.path_input, r"D:\");
    assert!(state.ctx.text_edit_focused());
}

#[test]
fn navigating_while_editing_preserves_literal_variables_in_the_new_folder() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Te".into())]);
    let current = r"D:\Folder%OS%";
    state.path_input = current.into();
    let action = state.render_at(current, vec![press(egui::Key::Enter)]);
    let Some(ToolbarAction::CommitPathInput(path)) = action else {
        panic!("expected the new address");
    };
    assert_eq!(state.suggestions.expand_input(&path), current);
}

#[test]
fn a_tab_pressed_after_an_editor_click_waits_for_the_current_listing() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\To".into())]);
    let finish = state.suggestions.delay_listing();
    let pos = Pos2::new(500.0, 13.0);
    state.render(vec![Event::PointerMoved(pos)]);
    let action = state.render(vec![
        button(pos, true),
        button(pos, false),
        press(egui::Key::Tab),
    ]);
    assert!(action.is_none(), "{action:?}");
    assert!(state.suggestions.awaiting_target());
    finish();
    assert!(state.render(vec![]).is_none());
    assert_eq!(state.path_input, r"C:\Tools\");
    assert!(state.ctx.text_edit_focused());
}

#[test]
fn leaving_the_open_share_during_confirmation_does_not_submit_the_old_address() {
    for key in [egui::Key::ArrowDown, egui::Key::Tab] {
        let mut state = editing();
        let mut item = state.current_items[1].clone();
        item.path = r"\\server\share\Test".into();
        state.current_items = Arc::new(vec![item]);
        state.render_at(
            r"\\server\share",
            vec![Event::Paste(r"\\server\share\Te".into()), press(key)],
        );
        assert!(state.suggestions.selected.is_some() || state.suggestions.completed.is_some());
        let action = state.render_at(r"\\server\other", vec![press(egui::Key::Enter)]);
        assert!(action.is_none(), "{key:?}: {action:?}");
        assert!(state.ctx.text_edit_focused());
        assert!(!state.suggestions.is_suggesting());
    }
}

#[test]
fn enter_while_waiting_for_a_selection_does_not_submit_the_partial_path() {
    for key in [egui::Key::ArrowDown, egui::Key::Tab] {
        let mut state = editing();
        state.render(vec![Event::Text(r"C:\Tex".into())]);
        let finish = state.suggestions.delay_listing();
        state.render(vec![press(key)]);
        let action = state.render(vec![press(egui::Key::Enter)]);
        assert!(action.is_none(), "{action:?}");
        assert!(state.ctx.text_edit_focused());
        assert!(!state.ctx.input(|i| i.key_pressed(egui::Key::Enter)));
        finish();
        assert!(state.render(vec![]).is_none());
        assert!(matches!(state.render(vec![press(egui::Key::Enter)]),
            Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: false })
                if path == std::path::Path::new(r"C:\Text.txt")));
    }
}

#[test]
fn enter_when_a_pending_tab_finishes_uses_the_completed_folder() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\To".into())]);
    let finish = state.suggestions.delay_listing();
    state.render(vec![press(egui::Key::Tab)]);
    finish();
    assert!(matches!(state.render(vec![press(egui::Key::Enter)]),
        Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: true })
            if path.as_os_str() == r"C:\Tools"));
    assert_eq!(state.path_input, r"C:\Tools\");
}

#[test]
fn enter_when_a_pending_choice_returns_no_matches_does_not_submit_the_prefix() {
    for key in [egui::Key::ArrowDown, egui::Key::Tab] {
        let mut state = editing();
        state.render(vec![Event::Text(r"C:\Te".into())]);
        let _finish = state.suggestions.delay_listing();
        state.render(vec![press(key)]);
        state.current_items = Arc::default();
        state.items_revision += 1;
        let action = state.render(vec![press(egui::Key::Enter)]);
        assert!(action.is_none(), "{key:?}: {action:?}");
        assert_eq!(state.path_input, r"C:\Te");
        assert!(state.ctx.text_edit_focused());
        assert!(!state.suggestions.awaiting_target());
        assert!(matches!(state.render(vec![press(egui::Key::Enter)]),
            Some(ToolbarAction::CommitPathInput(path)) if path == r"C:\Te"));
    }
}

#[test]
fn pending_tab_does_not_switch_to_another_item_when_its_selection_disappears() {
    let mut state = editing();
    state.render(vec![
        Event::Text(r"C:\Te".into()),
        press(egui::Key::ArrowUp),
    ]);
    assert_eq!(state.suggestions.selected, Some(1));
    let _finish = state.suggestions.delay_listing();
    state.render(vec![press(egui::Key::Tab)]);
    state.current_items = Arc::new(vec![FileEntry::from_path(r"C:\Test".into(), true)]);
    state.items_revision += 1;
    let action = state.render(vec![press(egui::Key::Enter)]);
    assert!(action.is_none(), "{action:?}");
    assert_eq!(state.path_input, r"C:\Te");
    assert_eq!(state.suggestions.len(), 1);
    assert!(state.ctx.text_edit_focused());
    state.render(vec![press(egui::Key::Tab)]);
    assert_eq!(state.path_input, r"C:\Test\");
}

#[test]
fn typing_after_an_unconfirmed_enter_cancels_the_pending_completion() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\T".into())]);
    let finish = state.suggestions.delay_listing();
    state.render(vec![press(egui::Key::Tab)]);
    let action = state.render(vec![press(egui::Key::Enter), Event::Text("o".into())]);
    assert!(action.is_none(), "{action:?}");
    finish();
    assert!(state.render(vec![]).is_none());
    assert_eq!(state.path_input, r"C:\To");
    assert_eq!(state.suggestions.len(), 1);
    assert!(state.ctx.text_edit_focused());
}

#[test]
fn events_after_enter_cannot_change_which_pending_choice_it_confirms() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Tex".into())]);
    let finish = state.suggestions.delay_listing();
    state.render(vec![press(egui::Key::Tab)]);
    finish();
    let action = state.render(vec![press(egui::Key::Enter), Event::Text("z".into())]);
    assert!(matches!(action,
        Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: false })
            if path == std::path::Path::new(r"C:\Text.txt")));
}

#[test]
fn enter_without_a_pending_selection_still_submits_the_typed_path() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Test".into())]);
    let _finish = state.suggestions.delay_listing();
    assert!(matches!(state.render(vec![press(egui::Key::Enter)]),
        Some(ToolbarAction::CommitPathInput(path)) if path == r"C:\Test"));
}

#[test]
fn enter_during_revalidation_keeps_the_selected_or_completed_file() {
    for key in [egui::Key::ArrowDown, egui::Key::Tab] {
        let mut state = editing();
        state.render(vec![Event::Text(r"C:\Tex".into()), press(key)]);
        let finish = state.suggestions.delay_listing();
        let action = state.render(vec![press(egui::Key::Enter)]);
        assert!(action.is_none(), "{action:?}");
        assert!(state.ctx.text_edit_focused());
        finish();
        assert!(state.render(vec![]).is_none());
        assert!(matches!(state.render(vec![press(egui::Key::Enter)]),
            Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: false })
                if path == std::path::Path::new(r"C:\Text.txt")));
    }
}

#[test]
fn pending_folder_revalidation_requires_a_new_enter_and_keeps_the_original_path() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\To".into()), press(egui::Key::Tab)]);
    let finish = state.suggestions.delay_listing();
    assert!(state.render(vec![press(egui::Key::Enter)]).is_none());
    assert!(state.ctx.text_edit_focused());
    finish();
    assert!(state.render(vec![]).is_none());
    assert_eq!(state.suggestions.len(), 0);
    assert!(matches!(state.render(vec![press(egui::Key::Enter)]),
        Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: true })
            if path.as_os_str() == r"C:\Tools"));
}

#[test]
fn replacing_a_completed_file_with_a_folder_cannot_redirect_enter() {
    for pending in [false, true] {
        let mut state = editing();
        state.render(vec![Event::Text(r"C:\Tex".into()), press(egui::Key::Tab)]);
        let _finish = pending.then(|| state.suggestions.delay_listing());
        state.current_items = Arc::new(vec![FileEntry::from_path(r"C:\Text.txt".into(), true)]);
        state.items_revision += 1;
        let action = state.render(vec![press(egui::Key::Enter)]);
        assert!(action.is_none(), "{action:?}");
        assert!(state.ctx.text_edit_focused());
        assert_eq!(state.path_input, r"C:\Text.txt");
        assert!(matches!(state.render(vec![press(egui::Key::Enter)]),
            Some(ToolbarAction::CommitPathInput(path)) if path == r"C:\Text.txt"));
    }
}

#[test]
fn replacing_a_completed_folder_with_a_file_cannot_redirect_enter() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\To".into()), press(egui::Key::Tab)]);
    state.current_items = Arc::new(vec![FileEntry::from_path(r"C:\Tools".into(), false)]);
    state.items_revision += 1;
    let action = state.render(vec![press(egui::Key::Enter)]);
    assert!(action.is_none(), "{action:?}");
    assert!(state.ctx.text_edit_focused());
    assert_eq!(state.path_input, r"C:\Tools\");
    assert!(state.suggestions.completed.is_none());
}

#[test]
fn enter_cannot_open_the_prefix_when_the_selected_item_just_disappeared() {
    for pending in [false, true] {
        let mut state = editing();
        let original = state.current_items.clone();
        Arc::make_mut(&mut state.current_items)
            .push(FileEntry::from_path(r"C:\Test2".into(), true));
        state.render(vec![
            Event::Text(r"C:\Test".into()),
            press(egui::Key::ArrowUp),
        ]);
        assert_eq!(state.suggestions.selected, Some(1));
        let _finish = pending.then(|| state.suggestions.delay_listing());
        state.current_items = original;
        state.items_revision += 1;
        let action = state.render(vec![press(egui::Key::Enter)]);
        assert!(action.is_none(), "{action:?}");
        assert!(state.ctx.text_edit_focused());
        assert_eq!(state.suggestions.selected, None);
        assert_eq!(state.path_input, r"C:\Test");
        assert!(matches!(state.render(vec![press(egui::Key::Enter)]),
            Some(ToolbarAction::CommitPathInput(path)) if path == r"C:\Test"));
    }
}

#[test]
fn clicking_in_the_editor_while_loading_cancels_tab_and_keeps_history_closed() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\To".into())]);
    let finish = state.suggestions.delay_listing();
    state.render(vec![press(egui::Key::Tab)]);
    let pos = Pos2::new(500.0, 13.0);
    state.render(vec![Event::PointerMoved(pos), button(pos, true)]);
    assert!(state.render(vec![button(pos, false)]).is_none());
    assert!(!state.show_address_history_menu);
    finish();
    state.render(vec![]);
    assert_eq!(state.path_input, r"C:\To");
    assert_eq!(state.suggestions.len(), 1);
}

#[test]
fn moving_the_caret_during_loading_cancels_the_pending_tab() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\To".into())]);
    let finish = state.suggestions.delay_listing();
    state.render(vec![press(egui::Key::Tab)]);
    state.render(vec![press(egui::Key::ArrowLeft)]);
    let caret = state.selection().primary.index;
    finish();
    assert!(state.render(vec![]).is_none());
    assert_eq!(state.path_input, r"C:\To");
    assert_eq!(state.selection().primary.index, caret);
    assert_eq!(state.suggestions.len(), 1);
}

#[test]
fn escape_cancels_a_pending_tab_without_discarding_the_address() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\To".into())]);
    let finish = state.suggestions.delay_listing();
    state.render(vec![press(egui::Key::Tab)]);
    let action = state.render(vec![press(egui::Key::Escape)]);
    assert!(action.is_none(), "{action:?}");
    finish();
    state.render(vec![]);
    assert!(state.ctx.text_edit_focused());
    assert_eq!(state.path_input, r"C:\To");
    assert_eq!(state.suggestions.len(), 0);
    assert!(matches!(
        state.render(vec![press(egui::Key::Escape)]),
        Some(ToolbarAction::CancelPathInput)
    ));
}

#[test]
fn refreshing_the_same_results_preserves_manual_scroll_until_the_prefix_changes() {
    let mut state = editing();
    state.current_items = Arc::new(
        (1..=30)
            .map(|i| FileEntry::from_path(format!(r"C:\Folder{i}").into(), true))
            .collect(),
    );
    state.render(vec![Event::Text(r"C:\Folder".into())]);
    state.render(vec![press(egui::Key::ArrowDown)]);
    state.render(vec![]);
    let pos = visible_row(&state, "Folder4").unwrap();
    state.render(vec![
        Event::PointerMoved(pos),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -400.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        },
    ]);
    for _ in 0..15 {
        state.render(vec![]);
    }
    assert!(visible_row(&state, "Folder18").is_some());
    state.items_revision += 1;
    state.render(vec![]);
    assert!(visible_row(&state, "Folder18").is_some());
    let finish = state.suggestions.delay_listing();
    state.render(vec![]);
    finish();
    state.render(vec![]);
    state.render(vec![]);
    assert_eq!(state.suggestions.selected, Some(0));
    assert!(visible_row(&state, "Folder18").is_some());
    state.render(vec![Event::Text("1".into())]);
    state.render(vec![]);
    assert!(visible_row(&state, "Folder1").is_some());
}
