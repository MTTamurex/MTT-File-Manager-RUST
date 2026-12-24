use super::*;
use egui::{Key, Modifiers};

fn key(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}

impl View {
    fn wheel(&mut self, state: &CleanupState, pos: Pos2, delta: f32) {
        // A continuous scroll gesture gives us the exact delta in one frame,
        // without mouse wheel smoothing carrying over to the other pane.
        let wheel = |phase, delta| Event::MouseWheel {
            phase,
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, delta),
            modifiers: Modifiers::NONE,
        };
        self.frame(
            state,
            vec![
                Event::PointerMoved(pos),
                wheel(egui::TouchPhase::Start, 0.0),
                wheel(egui::TouchPhase::Move, delta),
            ],
        );
        self.frame(state, vec![wheel(egui::TouchPhase::End, 0.0)]);
    }

    fn press(&mut self, state: &CleanupState, k: Key) -> ReviewActions {
        self.frame(
            state,
            vec![
                key(k, true, Modifiers::NONE),
                key(k, false, Modifiers::NONE),
            ],
        )
    }

    fn tab_to(&mut self, state: &CleanupState, label: &str) {
        let pos = self.find(label).center();
        for _ in 0..32 {
            self.press(state, Key::Tab);
            self.frame(state, vec![]);
            let Some(id) = self.ctx.memory(|m| m.focused()) else {
                continue;
            };
            let response = self.ctx.read_response(id).unwrap();
            let rect = self
                .ctx
                .layer_transform_to_global(response.layer_id)
                .unwrap_or_default()
                * response.rect;
            if rect.contains(pos) {
                return;
            }
        }
        panic!("Could not focus {label}");
    }
}

#[test]
fn keyboard_can_request_any_age_without_confirming_the_selection() {
    let state = review(2);
    let mut view = View::new(&state, vec2(400., 260.), 2.);
    view.tab_to(&state, &t!("cleanup.age_24h"));
    let choice = view.press(&state, Key::ArrowLeft);
    assert_eq!(choice.rescan_age, Some(CleanupAge::Any));
    assert!(!choice.confirm && !choice.list.changes_selection());
}

#[test]
fn keyboard_sorting_reverses_the_order_and_returns_a_scrolled_table_to_the_top() {
    let mut state = review(1000);
    state.active_category = Some(Category::CrashDumps);
    let mut view = View::new(&state, vec2(960., 720.), 1.);
    view.tab_to(&state, &t!("list_view.name"));
    let first = view.find("file00002.tmp");
    view.wheel(&state, first.center(), -400.);
    assert!(!view.texts().any(|(text, _)| text == "file00002.tmp"));
    for (key, expected) in [(Key::Space, "file00002.tmp"), (Key::Enter, "file00999.tmp")] {
        let action = view.press(&state, key);
        assert!(!action.confirm && !action.list.changes_selection());
        action.list.apply(&mut state);
        view.frame(&state, vec![]);
        assert_eq!(view.find(expected).top(), first.top());
        assert_eq!(state.selection.selected_count(), 1000);
    }
}

#[test]
fn reordering_during_a_mouse_press_does_not_toggle_a_different_row() {
    let mut state = review(2);
    let mut view = View::new(&state, vec2(960., 720.), 1.);
    view.tab_to(&state, &t!("list_view.name"));
    view.press(&state, Key::Enter).list.apply(&mut state);
    view.frame(&state, vec![]);
    let pos = view.find("file00000.tmp").center();
    view.pointer(&state, pos, true);
    view.press(&state, Key::Enter).list.apply(&mut state);
    view.frame(&state, vec![]);
    assert!(view.find("file00001.tmp").contains(pos));
    let released = view.pointer(&state, pos, false);
    assert!(!released.confirm && !released.list.changes_selection());
    view.click(&state, pos).list.apply(&mut state);
    assert!(state.selection.is_selected(0));
    assert!(!state.selection.is_selected(1));
}

#[test]
fn wheel_scrolls_each_pane_independently_in_a_zoomed_window() {
    let mut state = review(1000);
    state.active_category = Some(Category::CrashDumps);
    state.review_categories = Category::ALL.to_vec();
    let mut view = View::new(&state, vec2(400., 260.), 2.);
    view.frame(&state, vec![]);
    let category = t!("cleanup.category.crash_dumps");
    let left = view.find(&category);
    let first = view.find("file00002.tmp");
    assert!(left.right() < first.left());
    view.wheel(&state, first.center(), -240.);
    assert!(!view.texts().any(|(s, _)| s == "file00002.tmp"));
    assert_eq!(view.find(&category), left);
    view.wheel(&state, left.center(), 240.);
    let top = view.find(&t!("cleanup.category.user_temp"));
    assert!(top.top() > view.find(&t!("cleanup.categories")).bottom());
    view.click(&state, top.center()).list.apply(&mut state);
    assert_eq!(state.active_category, Some(Category::UserTemp));
    assert_eq!(state.selection.selected_count(), 1000);
}

#[test]
fn one_tab_per_file_and_focus_tracks_the_candidate_across_scroll() {
    let mut state = review(1000);
    state.active_category = Some(Category::CrashDumps);
    let mut view = View::new(&state, vec2(960., 720.), 1.);
    view.tab_to(&state, "file00005.tmp");
    view.press(&state, Key::Tab);
    let row = view.find("file00006.tmp");
    view.wheel(&state, row.center(), -64.);
    let moved = view.find("file00006.tmp");
    assert!(moved.top() < row.top());
    view.press(&state, Key::Space).list.apply(&mut state);
    assert!(!state.selection.is_selected(6));
    assert_eq!(state.selection.selected_count(), 999);
    view.click(&state, moved.left_center() - vec2(16., 0.))
        .list
        .apply(&mut state);
    assert_eq!(state.selection.selected_count(), 1000);
}

#[test]
fn tab_reaches_the_footer_without_traversing_the_entire_scan() {
    let mut state = review(10_000);
    state.active_category = Some(Category::CrashDumps);
    for size in [vec2(960., 720.), vec2(800., 520.), vec2(400., 260.)] {
        let mut view = View::new(&state, size, 1.);
        view.tab_to(&state, &t!("cleanup.recycle_toggle"));
        let toggle = view.press(&state, Key::Space);
        assert_eq!(toggle.mode, Some(CleanupDeleteMode::RecycleBin));
        assert!(!toggle.confirm);
    }
}

#[test]
fn a_click_started_in_recycle_mode_cannot_confirm_permanent_deletion() {
    let mut state = review(2);
    state.delete_mode = CleanupDeleteMode::RecycleBin;
    let mut view = View::new(&state, vec2(960., 720.), 1.);
    view.tab_to(&state, &t!("cleanup.recycle_toggle"));
    let pos = view.find(&t!("cleanup.clean_button")).center();
    view.pointer(&state, pos, true);
    let toggle = view.press(&state, Key::Space);
    assert_eq!(toggle.mode, Some(CleanupDeleteMode::Permanent));
    state.delete_mode = toggle.mode.unwrap();
    assert!(!view.pointer(&state, pos, false).confirm);
    let permanent = view.find(&t!("delete_engine.confirm_permanent")).center();
    assert!(view.click(&state, permanent).confirm);
}

#[test]
fn a_click_in_progress_cannot_confirm_an_expanded_selection() {
    let mut state = review(2);
    state.selection.set_selected(1, false);
    let mut view = View::new(&state, vec2(960., 720.), 1.);
    view.tab_to(&state, "file00001.tmp");
    let pos = view.find(&t!("delete_engine.confirm_permanent")).center();
    view.pointer(&state, pos, true);
    view.press(&state, Key::Space).list.apply(&mut state);
    assert_eq!(state.selection.selected_count(), 2);
    assert!(!view.pointer(&state, pos, false).confirm);
    assert!(view.click(&state, pos).confirm);
}

#[test]
fn changing_the_selected_file_during_a_press_invalidates_confirmation_even_with_equal_totals() {
    let mut state = review(2);
    state.selection.set_selected(1, false);
    let mut view = View::new(&state, vec2(960., 720.), 1.);
    view.tab_to(&state, "file00000.tmp");
    let pos = view.find(&t!("delete_engine.confirm_permanent")).center();
    view.pointer(&state, pos, true);
    view.press(&state, Key::Space).list.apply(&mut state);
    view.press(&state, Key::Tab);
    view.press(&state, Key::Space).list.apply(&mut state);
    view.frame(&state, vec![]);
    assert!(!state.selection.is_selected(0));
    assert!(state.selection.is_selected(1));
    assert_eq!(state.selection.selected_bytes(), 1024);
    assert!(!view.pointer(&state, pos, false).confirm);
    assert!(view.click(&state, pos).confirm);
}

#[test]
fn releasing_outside_the_moved_confirmation_or_cancel_button_keeps_the_review_open() {
    let state = review(2);
    for (label, confirm) in [
        (t!("delete_engine.confirm_permanent"), true),
        (t!("cleanup.cancel"), false),
    ] {
        let mut view = View::new(&state, vec2(960., 720.), 1.);
        let pos = view.find(&label).center();
        view.pointer(&state, pos, true);
        view.size = vec2(1300., 920.);
        view.frame(&state, vec![]);
        view.frame(&state, vec![]);
        let moved = view.find(&label);
        assert!(!moved.contains(pos));
        let released = view.pointer(&state, pos, false);
        assert!(!released.confirm && !released.close);
        let clicked = view.click(&state, moved.center());
        assert_eq!((clicked.confirm, clicked.close), (confirm, !confirm));
    }
}

#[test]
fn select_all_cannot_move_to_another_category_during_a_click() {
    let mut state = review(5);
    let mut view = View::new(&state, vec2(960., 720.), 1.);
    view.tab_to(&state, &t!("cleanup.category.crash_dumps"));
    let check = view.find(&t!("list_view.name")).left_center() - vec2(16., 0.);
    view.pointer(&state, check, true);
    view.press(&state, Key::Enter).list.apply(&mut state);
    assert_eq!(state.active_category, Some(Category::CrashDumps));
    view.pointer(&state, check, false).list.apply(&mut state);
    assert_eq!(state.selection.selected_count(), 5);
    view.click(&state, check).list.apply(&mut state);
    assert_eq!(state.selection.selected_count(), 2);
}

#[test]
fn keyboard_cannot_activate_or_toggle_a_category_scrolled_out_of_view() {
    for checkbox in [false, true] {
        let mut state = review(100);
        state.review_categories = Category::ALL.to_vec();
        state.active_category = Some(Category::SystemTemp);
        let mut view = View::new(&state, vec2(400., 260.), 2.);
        let category = t!("cleanup.category.user_temp");
        view.tab_to(&state, &category);
        if checkbox {
            view.press(&state, Key::Tab);
        }
        let id = view.ctx.memory(|m| m.focused()).unwrap();
        let before = view.ctx.read_response(id).unwrap();
        assert!(before.interact_rect.is_positive());
        let pos = view.find(&category).center();
        view.wheel(&state, pos, -400.);
        // Hit testing uses the rectangles from the preceding layout pass.
        view.frame(&state, vec![]);
        let after = view.ctx.read_response(id).unwrap();
        assert!(!after.interact_rect.is_positive(), "{checkbox}: {after:?}");
        view.press(&state, Key::Space).list.apply(&mut state);
        assert_eq!(state.active_category, Some(Category::SystemTemp));
        assert_eq!(state.selection.selected_count(), 100);
    }
}

#[test]
fn resizing_across_the_zoom_boundary_keeps_the_review_position() {
    let mut state = review(1000);
    state.active_category = Some(Category::CrashDumps);
    state.review_categories = Category::ALL.to_vec();
    let mut view = View::new(&state, vec2(960., 720.), 1.);
    let first = view.find("file00002.tmp");
    view.wheel(&state, first.center(), -280.);
    view.find("file00012.tmp");
    for size in [vec2(800., 520.), vec2(400., 260.), vec2(960., 720.)] {
        view.size = size;
        for _ in 0..3 {
            view.frame(&state, vec![]);
        }
        let category = view.find(&t!("cleanup.category.crash_dumps"));
        let file = view.find("file00012.tmp");
        assert!(category.left() < file.left());
        assert!(category.bottom() < view.find(&t!("cleanup.recycle_toggle")).top());
        assert!(!view.texts().any(|(s, _)| s == "file00002.tmp"));
        view.click(&state, file.center()).list.apply(&mut state);
        assert!(!state.selection.is_selected(12));
        state.selection.set_selected(12, true);
    }
}

#[test]
fn confirmation_requires_a_fresh_press_on_an_already_focused_button() {
    for (size, dpi) in [(vec2(960., 720.), 1.), (vec2(400., 260.), 2.)] {
        let state = review(2);
        let mut view = View::new(&state, size, dpi);
        let confirm = t!("delete_engine.confirm_permanent");
        let pos = view.find(&confirm).center();
        assert!(view.click(&state, pos).confirm);
        view.tab_to(&state, &t!("cleanup.recycle_toggle"));
        let tab_enter = view.frame(
            &state,
            vec![
                key(Key::Tab, true, Modifiers::NONE),
                key(Key::Tab, false, Modifiers::NONE),
                key(Key::Enter, true, Modifiers::NONE),
                key(Key::Enter, false, Modifiers::NONE),
            ],
        );
        assert!(!tab_enter.confirm);
        view.frame(&state, vec![]);
        for modifiers in [Modifiers::CTRL, Modifiers::ALT, Modifiers::SHIFT] {
            let action = view.frame(
                &state,
                vec![
                    key(Key::Enter, true, modifiers),
                    key(Key::Enter, false, modifiers),
                ],
            );
            assert!(!action.confirm, "{modifiers:?}");
        }
        let enter = key(Key::Enter, true, Modifiers::NONE);
        assert!(view.frame(&state, vec![enter.clone()]).confirm);
        assert!(!view.frame(&state, vec![enter]).confirm);
    }
}

#[test]
fn held_space_toggles_once_and_escape_wins_over_enter_on_close() {
    let mut state = review(2);
    let mut view = View::new(&state, vec2(960., 720.), 1.);
    view.tab_to(&state, &t!("cleanup.recycle_toggle"));
    let space = key(Key::Space, true, Modifiers::NONE);
    let toggle = view.frame(&state, vec![space.clone()]);
    assert_eq!(toggle.mode, Some(CleanupDeleteMode::RecycleBin));
    state.delete_mode = toggle.mode.unwrap();
    assert!(view.frame(&state, vec![space]).mode.is_none());
    view.frame(&state, vec![key(Key::Space, false, Modifiers::NONE)]);
    view.tab_to(&state, &t!("cleanup.clean_button"));
    let enter = key(Key::Enter, true, Modifiers::NONE);
    let escape = key(Key::Escape, true, Modifiers::NONE);
    let closing = view.frame(&state, vec![enter.clone(), escape.clone()]);
    assert!(closing.close && !closing.confirm);

    let mut next = egui::RawInput {
        events: vec![enter, escape],
        ..Default::default()
    };
    presentation::filter_held_keys(&view.ctx, &mut next);
    assert!(next.events.is_empty());
}
