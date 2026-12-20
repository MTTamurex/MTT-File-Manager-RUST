use super::*;

#[test]
fn clicking_a_suggestion_releases_the_editor_focus() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Te".into())]);
    assert!(matches!(
        click_popup_row(&mut state, "Text.txt"),
        Some(ToolbarAction::OpenAddressSuggestion { .. })
    ));
    assert!(!state.ctx.text_edit_focused());
}

#[test]
fn moving_after_releasing_a_popup_row_keeps_the_click_on_that_row() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Te".into())]);
    let row = press_popup_row(&mut state, "Test");
    let other = visible_row(&state, "Text.txt").unwrap();
    let action = state.render(vec![button(row, false), Event::PointerMoved(other)]);
    assert!(
        matches!(&action, Some(ToolbarAction::OpenAddressSuggestion { path, is_dir: true })
        if path == std::path::Path::new(r"C:\Test")),
        "{action:?}"
    );

    let mut state = editing();
    let row = press_popup_row(&mut state, "Folder");
    let action = state.render(vec![button(row, false), Event::PointerMoved(Pos2::ZERO)]);
    assert!(
        matches!(&action, Some(ToolbarAction::SelectAddressHistoryPath(path))
        if path == r"C:\Folder"),
        "{action:?}"
    );
}

#[test]
fn a_released_row_cannot_be_redirected_by_later_tab_or_typing() {
    for next in [press(egui::Key::Tab), Event::Text("s".into())] {
        let mut state = editing();
        state.render(vec![Event::Text(r"C:\Te".into())]);
        let pos = press_popup_row(&mut state, "Text.txt");
        let action = state.render(vec![button(pos, false), next, press(egui::Key::Enter)]);
        assert!(
            matches!(&action, Some(ToolbarAction::OpenAddressSuggestion { path, .. })
                if path == std::path::Path::new(r"C:\Text.txt")),
            "{action:?}"
        );
        assert!(!state.ctx.input(|i| i.key_pressed(egui::Key::Enter)));
    }
}

#[test]
fn typing_after_a_cancelled_click_is_kept() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\T".into())]);
    press_popup_row(&mut state, "Test");
    let other = visible_row(&state, "Tools").unwrap();
    let action = state.render(vec![button(other, false), Event::Text("o".into())]);
    assert!(action.is_none(), "{action:?}");
    assert!(state.render(vec![]).is_none());
    assert_eq!(state.path_input, r"C:\To");
    assert_eq!(state.suggestions.len(), 1);
}

#[test]
fn a_click_and_enter_in_one_frame_open_only_the_first_confirmed_item() {
    for click_first in [true, false] {
        let mut state = editing();
        state.render(vec![Event::Text(r"C:\Te".into())]);
        state.render(vec![press(egui::Key::ArrowDown)]);
        let row = press_popup_row(&mut state, "Text.txt");
        let mut events = vec![button(row, false), press(egui::Key::Enter)];
        if !click_first {
            events.reverse();
        }
        let action = state.render(events);
        let expected = if click_first {
            r"C:\Text.txt"
        } else {
            r"C:\Test"
        };
        assert!(
            matches!(&action, Some(ToolbarAction::OpenAddressSuggestion { path, .. })
                if path == std::path::Path::new(expected)),
            "click_first={click_first}: {action:?}"
        );
        assert!(!state.ctx.input(|i| i.key_pressed(egui::Key::Enter)));
    }
}

#[test]
fn a_paste_before_a_click_in_search_only_belongs_to_the_address_bar() {
    let mut state = editing();
    state.search_query = "query".into();
    state.render(vec![Event::Text(r"C:\Te".into())]);
    let pos = visible_row(&state, "query").unwrap();
    state.render(vec![Event::PointerMoved(pos)]);
    let action = state.render(vec![
        Event::Paste("st".into()),
        button(pos, true),
        button(pos, false),
    ]);
    assert_eq!(state.search_query, "query");
    assert!(
        matches!(action, Some(ToolbarAction::CancelPathInput)),
        "{action:?}"
    );
    assert!(state.ctx.text_edit_focused());
}

#[test]
fn address_confirmation_before_a_search_click_keeps_the_selected_destination() {
    for key in [egui::Key::Enter, egui::Key::Escape] {
        let mut state = editing();
        state.search_query = "query".into();
        state.render(vec![
            Event::Text(r"C:\Te".into()),
            press(egui::Key::ArrowDown),
        ]);
        let pos = visible_row(&state, "query").unwrap();
        state.render(vec![Event::PointerMoved(pos)]);
        let action = state.render(vec![press(key), button(pos, true), button(pos, false)]);
        assert_eq!(state.search_query, "query");
        if key == egui::Key::Enter {
            assert!(
                matches!(&action, Some(ToolbarAction::OpenAddressSuggestion { path, .. })
                    if path == std::path::Path::new(r"C:\Test")),
                "{action:?}"
            );
        } else {
            assert!(!matches!(action, Some(ToolbarAction::Search(_))));
            assert!(state.suggestions.selected.is_none());
        }
        assert!(!state.ctx.input(|input| input.key_pressed(key)));
    }
}

#[test]
fn enter_and_clicking_refresh_respect_the_order_of_the_actions() {
    for click_first in [true, false] {
        let mut state = editing();
        state.render(vec![Event::Text(r"C:\Te".into())]);
        state.render(vec![press(egui::Key::ArrowDown)]);
        let size = theme::ICON_SIZE_MD + theme::PADDING_SM * 2.0;
        let pos = Pos2::new((size + 8.0) * 3.0 + size * 0.5, size * 0.5);
        state.render(vec![Event::PointerMoved(pos)]);
        let mut events = vec![button(pos, true), button(pos, false)];
        events.insert(if click_first { 2 } else { 0 }, press(egui::Key::Enter));
        let action = state.render(events);
        assert!(
            matches!(
                (click_first, &action),
                (true, Some(ToolbarAction::Refresh))
                    | (false, Some(ToolbarAction::OpenAddressSuggestion { .. }))
            ),
            "{action:?}"
        );
        assert!(!state.ctx.input(|i| i.key_pressed(egui::Key::Enter)));
    }
}

#[test]
fn dismissing_suggestions_while_pressing_a_row_keeps_focus_on_release() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\Te".into())]);
    let pos = press_popup_row(&mut state, "Test");
    assert!(state.render(vec![press(egui::Key::Escape)]).is_none());
    let action = state.render(vec![button(pos, false)]);
    assert!(action.is_none(), "{action:?}");
    assert!(state.ctx.text_edit_focused());
    assert_eq!(state.path_input, r"C:\Te");
}

#[test]
fn moving_over_suggestions_after_an_outside_click_still_dismisses_the_editor() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\T".into())]);
    state.render(vec![]);
    let row = visible_row(&state, "Test").unwrap();
    let outside = Pos2::new(12.0, 300.0);
    state.render(vec![Event::PointerMoved(outside)]);
    state.render(vec![button(outside, true)]);
    let action = state.render(vec![button(outside, false), Event::PointerMoved(row)]);
    assert!(
        matches!(action, Some(ToolbarAction::CancelPathInput)),
        "{action:?}"
    );
}

#[test]
fn disappearing_popup_during_a_click_preserves_the_typed_address() {
    for same_frame in [false, true] {
        let mut state = editing();
        state.render(vec![Event::Text(r"C:\T".into())]);
        state.render(vec![]);
        let row = visible_row(&state, "Test").unwrap();
        state.render(vec![Event::PointerMoved(row)]);
        let mut events = vec![button(row, true)];
        if !same_frame {
            assert!(state.render(std::mem::take(&mut events)).is_none());
        }
        events.extend([Event::Text("z".into()), button(row, false)]);
        let action = state.render(events);
        assert!(action.is_none(), "{action:?}");
        assert_eq!(state.path_input, r"C:\Tz");
        assert!(state.ctx.text_edit_focused());
    }
}

#[test]
fn outside_click_still_cancels_after_a_popup_press_was_released() {
    let mut state = editing();
    state.render(vec![Event::Text(r"C:\T".into())]);
    let pos = press_popup_row(&mut state, "Test");
    assert!(state.render(vec![Event::Text("z".into())]).is_none());
    assert!(state.render(vec![button(pos, false)]).is_none());
    let outside = Pos2::new(10.0, 300.0);
    state.render(vec![Event::PointerMoved(outside), button(outside, true)]);
    assert!(matches!(
        state.render(vec![button(outside, false)]),
        Some(ToolbarAction::CancelPathInput)
    ));
}
