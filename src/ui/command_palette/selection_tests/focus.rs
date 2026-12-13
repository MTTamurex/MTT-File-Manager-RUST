use super::*;
use crate::ui::command_palette::{description_tests::text_bounds, tests::key};

#[test]
fn reopening_ignores_a_stationary_pointer_until_it_actually_moves() {
    let mut palette = Palette::new();
    palette.show_all();
    let output = palette.settle();
    let pointer = row_position(&output, Command::CloseTab);
    palette.frame(vec![egui::Event::PointerMoved(pointer)]);
    assert_eq!(palette.state.selected_command, Some(Command::CloseTab));
    palette.frame(vec![key(egui::Key::Escape)]);
    assert!(!palette.state.active);

    palette.state.open(None);
    let (_, output) = palette.frame(vec![]);
    palette.assert_help(&output, Command::NewTab);
    assert_eq!(
        palette.ctx.memory(|memory| memory.focused()),
        Some(input_id())
    );
    let (_, output) = palette.frame(vec![egui::Event::PointerMoved(
        pointer + egui::vec2(1.0, 0.0),
    )]);
    palette.assert_help(&output, Command::CloseTab);
}

#[test]
fn reopening_reveals_the_first_result_in_the_first_frame() {
    let mut palette = Palette::new();
    palette.show_all();
    palette.state.details_hidden = true;
    palette.settle();
    palette.frame(vec![key(egui::Key::ArrowUp)]);
    let output = palette.settle();
    assert!(has_text(&output, &t!(Command::DiskAnalysis.label_key())));
    assert!(!has_text(&output, &t!(Command::NewTab.label_key())));
    palette.frame(vec![key(egui::Key::Escape)]);
    assert!(!palette.state.active);

    palette.state.open(None);
    let (_, output) = palette.frame(vec![]);
    let title = t!(Command::NewTab.label_key());
    let (row, clip) =
        text_bounds(&output, &title).expect("first command must be painted in the list");
    assert!(clip.contains_rect(row));
    assert_eq!(palette.state.selected_command, Some(Command::NewTab));
}

#[test]
fn search_undo_is_limited_to_the_current_opening() {
    let mut palette = Palette::new();
    palette.state.query = t!("command_palette.tabs").to_string();
    palette.settle();
    assert!(!palette.state.query.is_empty());
    palette.frame(vec![key(egui::Key::Escape)]);
    palette.state.open(None);
    palette.settle();

    let undo = || {
        vec![
            egui::Event::Key {
                key: egui::Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
            },
            key_up(egui::Key::Z),
        ]
    };
    palette.frame(undo());
    assert!(
        palette.state.query.is_empty(),
        "undo must not restore the previous search"
    );
    palette.frame(vec![egui::Event::Text("sample".into())]);
    assert_eq!(palette.state.query, "sample");
    palette.frame(undo());
    assert!(
        palette.state.query.is_empty(),
        "undo must still work during this search"
    );
}

#[test]
fn tabbing_reveals_a_focused_row_below_the_initial_viewport() {
    let mut palette = Palette::new();
    palette.show_all();
    palette.state.details_hidden = true;
    palette.context.disk_analysis_drive = Some('D');
    let output = palette.settle();
    let title = t!(Command::DiskAnalysis.label_key());
    assert!(!has_text(&output, &title));
    for _ in 0..crate::app::command_palette::catalog::COMMANDS.len() * 2 {
        palette.frame(vec![key(egui::Key::Tab), key_up(egui::Key::Tab)]);
        if palette.state.selected_command == Some(Command::DiskAnalysis) {
            let (_, output) = palette.frame(vec![]);
            let (row, clip) = text_bounds(&output, &title).expect("focused row must be painted");
            assert!(clip.contains_rect(row));
            return;
        }
    }
    panic!("Tab must eventually focus the last available command");
}

#[test]
fn hovering_a_different_row_returns_keyboard_focus_to_search() {
    let mut palette = Palette::new();
    palette.settle();
    for _ in 0..20 {
        let (_, output) = palette.frame(vec![key(egui::Key::Tab), key_up(egui::Key::Tab)]);
        if palette.state.selected_command == Some(Command::CloseTab) {
            let pointer = row_position(&output, Command::ReopenTab);
            let (_, output) = palette.frame(vec![egui::Event::PointerMoved(pointer)]);
            palette.assert_help(&output, Command::ReopenTab);
            assert_eq!(
                palette.ctx.memory(|memory| memory.focused()),
                Some(input_id())
            );
            assert_eq!(
                palette.frame(vec![key(egui::Key::Enter)]).0,
                Some(Command::ReopenTab)
            );
            return;
        }
    }
    panic!("Tab must eventually focus Close current tab");
}

#[test]
fn vertical_arrows_keep_keyboard_focus_in_the_search_field() {
    let mut palette = Palette::new();
    palette.show_all();
    palette.settle();
    // Tab moves keyboard focus off the field, onto the palette's other widgets.
    palette.frame(vec![key(egui::Key::Tab), key_up(egui::Key::Tab)]);
    palette.frame(vec![]);
    assert_ne!(
        palette.ctx.memory(|memory| memory.focused()),
        Some(input_id())
    );
    for arrow in [
        egui::Key::ArrowDown,
        egui::Key::ArrowDown,
        egui::Key::ArrowUp,
    ] {
        palette.frame(vec![key(arrow), key_up(arrow)]);
        // egui moves focus between frames; the next frame must still find it in the field.
        palette.frame(vec![]);
        assert_eq!(
            palette.ctx.memory(|memory| memory.focused()),
            Some(input_id()),
            "{arrow:?} must not move focus out of the search field"
        );
    }
}
