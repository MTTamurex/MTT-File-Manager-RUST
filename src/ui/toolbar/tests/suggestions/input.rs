use super::*;

#[test]
fn paste_on_the_activation_frame_replaces_the_selected_address() {
    let mut state = ToolbarTestState {
        path_input: r"C:\".into(),
        is_editing_path: true,
        address_bar_focus_request: true,
        current_items: Arc::new(vec![FileEntry::from_path(r"C:\Tools".into(), true)]),
        ..Default::default()
    };
    state.render(vec![Event::Paste(r"C:\To".into())]);
    assert_eq!(state.path_input, r"C:\To");
    assert!(state.selection().is_empty());
    assert_eq!(state.suggestions.len(), 1);
    state.render(vec![press(egui::Key::Tab)]);
    assert_eq!(state.path_input, r"C:\Tools\");
}

#[test]
fn escape_on_address_activation_does_not_clear_the_previous_search() {
    let mut state = from_search();
    let action = state.render(vec![
        Event::Paste(r"C:\To".into()),
        press(egui::Key::Escape),
    ]);
    assert_eq!(state.search_query, "query");
    assert!(action.is_none(), "{action:?}");
    assert_eq!(state.path_input, r"C:\To");
    assert_eq!(state.suggestions.len(), 0);
    assert!(state.ctx.text_edit_focused());
}

#[test]
fn the_previous_search_cannot_take_keys_after_address_activation() {
    for key in [egui::Key::Enter, egui::Key::Escape] {
        let mut state = from_search();
        state.render(vec![
            Event::Paste(r"C:\To".into()),
            press(egui::Key::ArrowDown),
        ]);
        let action = state.render(vec![press(key)]);
        assert_eq!(state.search_query, "query");
        if key == egui::Key::Enter {
            assert!(
                matches!(&action, Some(ToolbarAction::OpenAddressSuggestion { path, .. })
                    if path == std::path::Path::new(r"C:\Tools")),
                "{action:?}"
            );
        } else {
            assert!(action.is_none(), "{action:?}");
            assert!(state.ctx.text_edit_focused());
            assert_eq!(state.suggestions.len(), 0);
        }
    }
}

#[test]
fn waiting_for_tab_on_address_activation_does_not_submit_the_previous_search() {
    let mut state = from_search();
    state.current_items = Arc::new(vec![FileEntry::from_path(r"C:\Tools".into(), true); 1025]);
    let action = state.render(vec![
        Event::Paste(r"C:\To".into()),
        press(egui::Key::Tab),
        press(egui::Key::Enter),
    ]);
    assert!(action.is_none(), "{action:?}");
    assert_eq!(state.search_query, "query");
    assert!(state.suggestions.awaiting_target());
    assert!(state.ctx.text_edit_focused());
}

fn from_search() -> ToolbarTestState {
    let mut state = ToolbarTestState {
        search_query: "query".into(),
        current_items: Arc::new(vec![FileEntry::from_path(r"C:\Tools".into(), true)]),
        ..Default::default()
    };
    state.render(vec![]);
    let pos = visible_row(&state, "query").expect("search field");
    state.render(vec![Event::PointerMoved(pos), button(pos, true)]);
    state.render(vec![button(pos, false)]);
    assert!(state.ctx.text_edit_focused());
    state.path_input = r"C:\".into();
    state.is_editing_path = true;
    state.address_bar_focus_request = true;
    state
}

#[test]
fn tab_then_enter_opens_the_same_literal_folder_as_a_click() {
    let mut state = editing();
    state.current_items = Arc::new(vec![FileEntry::from_path(r"C:\Folder%OS%".into(), true)]);
    state.render(vec![Event::Text(r"C:\Fo".into())]);
    assert!(state.render(vec![press(egui::Key::Tab)]).is_none());
    assert_eq!(state.path_input, r"C:\Folder%OS%\");
    let action = state.render(vec![press(egui::Key::Enter)]);
    assert!(
        matches!(&action, Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: true })
        if path.as_os_str() == r"C:\Folder%OS%"),
        "{action:?}"
    );
}

#[test]
fn refocusing_while_editing_selects_the_text_and_drops_the_old_selection() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Te".into())]);
    state.render(vec![press(egui::Key::ArrowDown)]);
    state.render(vec![Event::Key {
        key: egui::Key::L,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::CTRL,
    }]);
    assert_eq!(state.suggestions.selected, None);
    assert_eq!(state.selection().as_sorted_char_range(), 0.into()..5.into());
    state.render(vec![Event::Paste(r"C:\To".into())]);
    assert_eq!(state.path_input, r"C:\To");
}

#[test]
fn arrows_before_a_pending_tab_choose_the_same_item_as_a_loaded_folder() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\T".into())]);
    let finish = state.suggestions.delay_listing();
    state.render(vec![
        press(egui::Key::ArrowDown),
        press(egui::Key::ArrowDown),
        press(egui::Key::Tab),
    ]);
    finish();
    assert!(state.render(vec![]).is_none());
    assert_eq!(state.path_input, r"C:\Tools\");
}

#[test]
fn tab_keeps_focus_while_the_address_is_empty_or_incomplete() {
    for text in ["", "C:", "%TEMP%"] {
        let mut state = editing();
        state.render(vec![press(egui::Key::Backspace)]);
        if !text.is_empty() {
            state.render(vec![Event::Text(text.into())]);
        }
        let action = state.render(vec![press(egui::Key::Tab)]);
        assert!(action.is_none(), "{text}: {action:?}");
        assert!(state.ctx.text_edit_focused());
        assert!(!state.ctx.input(|i| i.key_pressed(egui::Key::Tab)));
        assert_eq!(state.path_input, text);
    }
}

#[test]
fn cursor_keys_used_before_enter_cannot_move_the_file_view_selection() {
    use egui::Key::{ArrowLeft, ArrowRight, Enter, PageDown, PageUp, Tab};
    for key in [ArrowLeft, ArrowRight, PageUp, PageDown] {
        let mut state = editing();
        state.render(vec![Event::Text(r"C:\Tex".into()), press(Tab)]);
        let action = state.render(vec![press(key), press(Enter)]);
        assert!(matches!(
            action,
            Some(ToolbarAction::OpenAddressSuggestion { .. })
        ));
        assert!(!state.ctx.egui_wants_keyboard_input());
        assert!(!state.ctx.input(|i| i.key_pressed(key)), "{key:?}");
    }
}

#[test]
fn tab_with_no_matches_leaves_the_prefix_ready_for_correction() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Tz".into())]);
    assert_eq!(state.suggestions.len(), 0);
    let action = state.render(vec![press(egui::Key::Tab)]);
    assert!(action.is_none(), "{action:?}");
    assert_eq!(state.path_input, r"C:\Tz");
    assert!(state.ctx.text_edit_focused());
    state.render(vec![press(egui::Key::Backspace)]);
    assert_eq!(state.suggestions.len(), 3);
}

#[test]
fn tab_preserves_a_typed_or_completed_folder_ending_in_a_separator() {
    for complete in [false, true] {
        let mut state = editing();
        if complete {
            state.render(vec![Event::Text(r"C:\To".into()), press(egui::Key::Tab)]);
        } else {
            state.render(vec![Event::Paste(r"C:\Tools\".into())]);
        }
        assert_eq!(state.path_input, r"C:\Tools\");
        let action = state.render(vec![press(egui::Key::Tab)]);
        assert!(action.is_none(), "{action:?}");
        assert!(state.ctx.text_edit_focused());
        assert_eq!(state.path_input, r"C:\Tools\");
    }
}

#[test]
fn archives_sort_after_folders_and_tab_preserves_the_exact_file_path() {
    let mut state = editing();
    // The file view marks archives as navigable directories.
    let mut archive = FileEntry::from_path(r"C:\Table.zip".into(), true);
    archive.size = 128;
    Arc::make_mut(&mut state.current_items).push(archive);
    state.render(vec![Event::Text(r"C:\T".into())]);
    assert_eq!(state.suggestions.get(0).name, "Test");
    assert_eq!(state.suggestions.get(1).name, "Tools");
    assert_eq!(state.suggestions.get(2).name, "Table.zip");
    assert_eq!(state.suggestions.get(3).name, "Text.txt");
    assert!(state
        .render(vec![Event::Text("a".into()), press(egui::Key::Tab)])
        .is_none());
    assert_eq!(state.path_input, r"C:\Table.zip");
    assert!(matches!(state.render(vec![press(egui::Key::Enter)]),
        Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: false })
            if path == std::path::Path::new(r"C:\Table.zip")));
}

#[test]
fn escape_keeps_the_characters_typed_before_it_in_the_same_frame() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\T".into())]);
    let action = state.render(vec![Event::Text("e".into()), press(egui::Key::Escape)]);
    assert!(action.is_none(), "{action:?}");
    assert_eq!(state.path_input, r"C:\Te");
    assert_eq!(state.suggestions.len(), 0);
    assert!(state.ctx.text_edit_focused());
}

#[test]
fn typing_after_escape_starts_a_new_query_even_within_one_frame() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\T".into())]);
    let action = state.render(vec![
        press(egui::Key::Escape),
        Event::Text("e".into()),
        press(egui::Key::ArrowDown),
    ]);
    assert!(action.is_none(), "{action:?}");
    assert!(state.render(vec![]).is_none());
    assert_eq!(state.path_input, r"C:\Te");
    assert_eq!(state.suggestions.len(), 2);
    assert_eq!(state.suggestions.selected, Some(0));
    assert!(state.ctx.text_edit_focused());
}

#[test]
fn escape_after_an_arrow_keeps_the_following_text() {
    let mut state = editing();
    state.render(vec![
        Event::Text(r"C:\T".into()),
        press(egui::Key::ArrowDown),
        press(egui::Key::Escape),
        Event::Text("o".into()),
    ]);
    assert!(state.render(vec![]).is_none());
    assert_eq!(state.path_input, r"C:\To");
    assert_eq!(state.suggestions.len(), 1);
    assert_eq!(state.suggestions.selected, None);
}

#[test]
fn tab_after_dismissing_matches_does_not_cancel_the_edit() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\T".into())]);
    state.render(vec![press(egui::Key::Escape)]);
    let action = state.render(vec![press(egui::Key::Tab)]);
    assert!(action.is_none(), "{action:?}");
    assert_eq!(state.path_input, r"C:\T");
    assert!(state.ctx.text_edit_focused());
    state.render(vec![Event::Text("e".into())]);
    assert_eq!(state.suggestions.len(), 2);
}

#[test]
fn only_the_first_of_enter_and_escape_applies_to_the_current_selection() {
    for enter_first in [false, true] {
        let mut state = editing();
        state.render(vec![
            Event::Text(r"C:\Te".into()),
            press(egui::Key::ArrowDown),
        ]);
        let mut events = vec![press(egui::Key::Enter), press(egui::Key::Escape)];
        if !enter_first {
            events.reverse();
        }
        let action = state.render(events);
        if enter_first {
            assert!(
                matches!(action, Some(ToolbarAction::OpenAddressSuggestion { path, .. })
                if path == std::path::Path::new(r"C:\Test"))
            );
        } else {
            assert!(action.is_none(), "{action:?}");
            assert!(state.ctx.text_edit_focused());
        }
        assert!(!state.ctx.input(|i| i.key_pressed(egui::Key::Enter)));
        assert!(!state.ctx.input(|i| i.key_pressed(egui::Key::Escape)));
    }
}

#[test]
fn confirming_an_address_leaves_no_enter_for_the_file_view_in_that_frame() {
    for (select, modified_index) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
        let mut state = editing();
        state.render(vec![Event::Text(r"C:\Test".into())]);
        if select {
            state.render(vec![press(egui::Key::ArrowDown)]);
        }
        let mut events = vec![press(egui::Key::Enter); 2];
        if let Event::Key { modifiers, .. } = &mut events[modified_index] {
            *modifiers = egui::Modifiers::CTRL;
        }
        let action = state.render(events);
        assert!(matches!(
            (select, action),
            (true, Some(ToolbarAction::OpenAddressSuggestion { .. }))
                | (false, Some(ToolbarAction::CommitPathInput(_)))
        ));
        assert!(!state.ctx.input(|i| i.key_pressed(egui::Key::Enter)));
    }
}

#[test]
fn clicking_a_navigation_button_while_suggesting_keeps_the_button_action() {
    let size = theme::ICON_SIZE_MD + theme::PADDING_SM * 2.0;
    for index in [2, 3] {
        let mut state = editing();
        state.render(vec![Event::Text(r"C:\T".into())]);
        state.render(vec![press(egui::Key::ArrowDown)]);
        let pos = Pos2::new((size + 8.0) * index as f32 + size * 0.5, size * 0.5);
        state.render(vec![Event::PointerMoved(pos)]);
        let action = state.render(vec![button(pos, true), button(pos, false)]);
        assert!(
            matches!(
                (index, &action),
                (2, Some(ToolbarAction::GoUp)) | (3, Some(ToolbarAction::Refresh))
            ),
            "{index}: {action:?}"
        );
    }
}

#[test]
fn clearing_search_while_suggesting_still_requests_a_filter_update() {
    let mut state = editing();
    state.search_query = "query".into();
    state.render(vec![Event::Text(r"C:\T".into())]);
    state.render(vec![]);
    let clear = state
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::LineSegment { points, .. }
                if points[0].x > 700.0 && points[1] - points[0] == Vec2::splat(8.0) =>
            {
                Some(points[0] + Vec2::splat(4.0))
            }
            _ => None,
        })
        .expect("search clear button");
    state.render(vec![Event::PointerMoved(clear)]);
    let action = state.render(vec![button(clear, true), button(clear, false)]);
    assert!(state.search_query.is_empty());
    assert!(
        matches!(&action, Some(ToolbarAction::Search(text)) if text.is_empty()),
        "{action:?}"
    );
}
