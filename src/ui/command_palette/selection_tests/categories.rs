use super::*;
use crate::ui::command_palette::{categories::chip_focused, tests::key};

/// One frame per key and no idle frame in between: egui repaints only on input, so the
/// palette must already know where focus is when the next key arrives.
fn press(palette: &mut Palette, arrow: egui::Key) {
    palette.frame(vec![key(arrow), key_up(arrow)]);
}

fn focused(palette: &Palette) -> Option<egui::Id> {
    palette.ctx.memory(|memory| memory.focused())
}

#[test]
fn horizontal_arrows_step_categories_while_the_query_is_empty() {
    let mut palette = Palette::new();
    palette.show_all();
    palette.settle();
    press(&mut palette, egui::Key::ArrowLeft);
    assert_eq!(palette.state.category, None, "All is first: no wrapping");
    press(&mut palette, egui::Key::ArrowRight);
    assert_eq!(palette.state.category, Some("command_palette.tabs"));
    press(&mut palette, egui::Key::ArrowRight);
    assert_eq!(palette.state.category, Some("command_palette.navigation"));
    assert_eq!(
        palette.state.selected, 0,
        "a new category starts at its first row"
    );
    press(&mut palette, egui::Key::ArrowLeft);
    assert_eq!(palette.state.category, Some("command_palette.tabs"));
    assert_eq!(
        palette.ctx.memory(|memory| memory.focused()),
        Some(input_id()),
        "stepping from the field keeps typing focus there"
    );
}

#[test]
fn horizontal_arrows_move_the_caret_once_the_query_has_text() {
    let mut palette = Palette::new();
    palette.show_all();
    palette.settle();
    palette.frame(vec![egui::Event::Text("tab".into())]);
    press(&mut palette, egui::Key::ArrowRight);
    press(&mut palette, egui::Key::ArrowLeft);
    assert_eq!(palette.state.category, None);
    assert_eq!(palette.state.query, "tab");
}

#[test]
fn horizontal_arrows_on_a_focused_chip_move_focus_with_the_category() {
    let mut palette = Palette::new();
    palette.show_all();
    palette.settle();
    // Tab from the field reaches the first category chip ("All").
    for _ in 0..crate::app::command_palette::catalog::COMMANDS.len() {
        press(&mut palette, egui::Key::Tab);
        if chip_focused(focused(&palette)) {
            break;
        }
    }
    assert!(chip_focused(focused(&palette)), "Tab must reach a chip");
    let before = palette.state.category;
    let chip = focused(&palette);
    // The very first arrow after Tab must switch the category, not only move focus.
    press(&mut palette, egui::Key::ArrowRight);
    assert_ne!(palette.state.category, before);
    assert!(chip_focused(focused(&palette)), "focus stays on the chips");
    assert_ne!(focused(&palette), chip, "focus follows the new category");
}

#[test]
fn arrows_after_clicking_the_selected_chip_still_move_the_caret() {
    use super::super::description_tests::text_bounds;
    let mut palette = Palette::new();
    palette.show_all();
    palette.state.query = "tab".into();
    let output = palette.settle();
    let (all, _) = text_bounds(&output, &t!("command_palette.all")).unwrap();
    palette.click(all.center());
    assert_eq!(
        focused(&palette),
        Some(input_id()),
        "a click returns focus to the field"
    );
    press(&mut palette, egui::Key::ArrowLeft);
    assert_eq!(palette.state.category, None);
    assert_eq!(palette.state.query, "tab");
}
