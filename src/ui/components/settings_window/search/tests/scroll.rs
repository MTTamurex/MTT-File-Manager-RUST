use super::*;

#[test]
fn scrolling_the_results_does_not_change_the_previous_page_offset() {
    let mut window = Window::new();
    window.section = SettingsSection::Shortcuts;
    let first = t!(ShortcutAction::NewTab.translation_key());
    window.frame(vec![]);
    assert!(text(&window.frame(vec![]), &first).is_some());
    window.frame(vec![
        key(Key::F),
        Event::Text(t!("settings.shortcuts").into_owned()),
    ]);
    window.frame(vec![key(Key::ArrowDown); 20]);
    let output = window.frame(vec![]);
    let state = window.state();
    let selected = state.results.iter().nth(20).unwrap();
    assert!(text(&output, &selected.title).is_some());
    assert!(text(&output, &first).is_none());
    window.frame(vec![key(Key::Escape)]);
    assert!(text(&window.frame(vec![]), &first).is_some());
}

#[test]
fn small_windows_reveal_the_last_match_and_its_destination_in_both_scroll_areas() {
    let mut window = Window::new();
    window.size = vec2(490.0, 300.0);
    window.frame(vec![]);
    window.frame(vec![
        key(Key::F),
        Event::Text(t!("settings.shortcuts").into_owned()),
    ]);
    window.frame(vec![]);
    let count = window.state().results.iter().len();
    window.frame(vec![key(Key::ArrowDown); count]);
    let title = window.state().results.iter().last().unwrap().title.clone();
    assert!(
        text(&window.frame(vec![]), &title).is_some(),
        "selected result"
    );
    window.frame(vec![key(Key::Enter)]);
    assert_eq!(window.section, SettingsSection::Shortcuts);
    window.frame(vec![]);
    window.frame(vec![]);
    assert!(text(&window.frame(vec![]), &title).is_some(), "destination");
}
