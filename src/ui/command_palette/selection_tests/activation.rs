use super::*;
use crate::ui::command_palette::{description_tests::text_bounds, tests::key};

#[test]
fn confirming_the_command_bar_does_not_pass_held_enter_to_files() {
    use crate::ui::components::copy_progress_panel::filter_held_keys;
    let mut palette = Palette::new();
    palette.state.category = Some("command_palette.views");
    palette.state.query = "Ctrl+Shift+B".into();
    palette.state.available_only = true;
    let output = palette.settle();
    palette.assert_help(&output, Command::ToggleCommandBar);
    assert_eq!(
        palette.frame(vec![key(egui::Key::Enter)]).0,
        Some(Command::ToggleCommandBar)
    );
    assert!(!palette.state.active);
    let mut raw = egui::RawInput {
        events: vec![key(egui::Key::Enter)],
        ..Default::default()
    };
    filter_held_keys(&palette.ctx, &mut raw);
    assert!(raw.events.is_empty());
    raw.events = vec![key_up(egui::Key::Enter), key(egui::Key::Enter)];
    filter_held_keys(&palette.ctx, &mut raw);
    assert_eq!(raw.events.len(), 2);
}

#[test]
fn pointer_release_cannot_run_a_command_that_replaced_the_pressed_target() {
    for use_footer in [false, true] {
        let mut palette = Palette::new();
        palette.state.available_only = true;
        let output = palette.settle();
        let pos = if use_footer {
            text_bounds(&output, &t!("command_palette.run"))
                .unwrap()
                .0
                .center()
        } else {
            row_position(&output, Command::NewTab)
        };
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        palette.frame(vec![egui::Event::PointerMoved(pos), button(true)]);
        palette.context.can_add_tab = false;
        let (executed, output) = palette.frame(vec![button(false)]);
        assert_eq!(executed, None, "footer={use_footer}");
        assert!(palette.state.active);
        palette.assert_help(&output, Command::CloseTab);
        assert_eq!(
            palette.frame(vec![key(egui::Key::Enter)]).0,
            Some(Command::CloseTab)
        );
    }
}

#[test]
fn enter_and_its_repeats_do_not_confirm_an_unexpected_replacement() {
    let mut palette = Palette::new();
    palette.state.available_only = true;
    palette.settle();
    palette.context.can_add_tab = false;
    assert_eq!(palette.frame(vec![key(egui::Key::Enter)]).0, None);
    assert_eq!(palette.frame(vec![key(egui::Key::Enter)]).0, None);
    assert!(palette.state.active);
    palette.frame(vec![key_up(egui::Key::Enter)]);
    assert_eq!(
        palette.frame(vec![key(egui::Key::Enter)]).0,
        Some(Command::CloseTab)
    );
}

#[test]
fn enter_that_confirms_ime_text_does_not_execute_a_command() {
    let mut palette = Palette::new();
    palette.show_all();
    palette.settle();
    let tabs = t!(Command::NewTab.label_key()).to_string();
    let (executed, _) = palette.frame(vec![
        key(egui::Key::Enter),
        egui::Event::Ime(egui::ImeEvent::Commit(tabs.clone())),
    ]);
    assert_eq!(executed, None);
    assert_eq!(palette.state.query, tabs);
    palette.frame(vec![key_up(egui::Key::Enter)]);
    assert_eq!(
        palette.frame(vec![key(egui::Key::Enter)]).0,
        Some(Command::NewTab)
    );
}

#[test]
fn ime_preedit_keeps_enter_and_arrows_out_of_the_list_across_frames() {
    let mut palette = Palette::new();
    palette.show_all();
    palette.settle();
    let tabs = t!(Command::NewTab.label_key()).to_string();
    palette.frame(vec![egui::Event::Ime(egui::ImeEvent::Preedit {
        text: tabs.clone(),
        active_range_chars: None,
    })]);
    assert_eq!(palette.state.query, tabs);
    assert_eq!(palette.state.selected_command, Some(Command::NewTab));
    palette.frame(vec![
        key(egui::Key::ArrowDown),
        key_up(egui::Key::ArrowDown),
    ]);
    assert_eq!(palette.state.selected_command, Some(Command::NewTab));
    assert_eq!(
        palette
            .frame(vec![key(egui::Key::Enter), key_up(egui::Key::Enter)])
            .0,
        None
    );
    assert!(palette.state.active);

    palette.frame(vec![egui::Event::Ime(egui::ImeEvent::Commit(tabs.clone()))]);
    assert_eq!(palette.state.query, tabs);
    assert_eq!(
        palette.frame(vec![key(egui::Key::Enter)]).0,
        Some(Command::NewTab)
    );
}

#[test]
fn remapping_a_matching_shortcut_does_not_run_the_command_that_replaced_it() {
    use crate::app::shortcuts::{ShortcutAction, ShortcutBinding};
    let mut palette = Palette::new();
    palette.state.query = "Ctrl+T".into();
    let output = palette.settle();
    palette.assert_help(&output, Command::NewTab);

    palette
        .shortcuts
        .set(ShortcutAction::NewTab, ShortcutBinding::ctrl(egui::Key::N));
    palette.shortcuts.set(
        ShortcutAction::CloseTab,
        ShortcutBinding::ctrl(egui::Key::T),
    );
    let (executed, output) = palette.frame(vec![key(egui::Key::Enter)]);
    assert_eq!(executed, None);
    palette.assert_help(&output, Command::CloseTab);
    palette.frame(vec![key_up(egui::Key::Enter)]);
    assert_eq!(
        palette.frame(vec![key(egui::Key::Enter)]).0,
        Some(Command::CloseTab)
    );
}
