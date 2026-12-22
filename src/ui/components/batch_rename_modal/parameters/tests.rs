use super::*;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Shape};

#[test]
fn undo_in_find_does_not_restore_the_base_name() {
    let ctx = egui::Context::default();
    let mut state = BatchRenameState::new(vec!["file.txt".into(), "other.txt".into()]);
    let frame = |state: &mut BatchRenameState, events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                render(ui, state, false, |_, name| name);
            },
        )
    };
    let focus = |state: &mut BatchRenameState, label: &str| {
        let _ = frame(state, vec![]);
        let output = frame(state, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + egui::vec2(2.0, 3.0))
                }
                _ => None,
            })
            .expect("visible text field");
        for pressed in [true, false] {
            let click = Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let _ = frame(state, vec![Event::PointerMoved(pos), click]);
        }
        let _ = frame(state, vec![]);
        ctx.memory(|memory| memory.focused())
            .expect("focused field")
    };
    let base = focus(&mut state, "file");
    ctx.memory_mut(|memory| memory.surrender_focus(base));
    state.method = RenameMethod::Replace;
    let find = focus(&mut state, &t!("batch_rename.find_hint"));
    let undo = Event::Key {
        key: Key::Z,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::CTRL | Modifiers::COMMAND,
    };
    let _ = frame(&mut state, vec![undo]);
    assert!(state.replace.find.is_empty());
    let replacement = focus(&mut state, &t!("batch_rename.replace_with_hint"));
    assert_ne!(base, find);
    assert_ne!(find, replacement);
    assert_ne!(base, replacement);
}

#[test]
fn hovering_a_choice_neither_moves_the_rows_nor_adds_a_scrollbar() {
    use crate::app::navigation_state::ThemeMode;

    for mode in [
        ThemeMode::Light,
        ThemeMode::Dark,
        ThemeMode::DarkDeep,
        ThemeMode::GitHubDark,
        ThemeMode::SoftGraphite,
        ThemeMode::WarmIvory,
    ] {
        for text_scale in [1.0, 1.2] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            theme::apply_theme_visuals(&ctx, mode);
            let mut fonts = egui::FontDefinitions::default();
            crate::ui::fonts::install_system_fonts(&mut fonts);
            crate::ui::fonts::sizing::apply(&mut fonts, text_scale);
            ctx.set_fonts(fonts);
            let names = RenameMethod::ALL.map(|method| method.display_name());
            let mut method = RenameMethod::Template;
            let mut time = 0.0;
            let mut frame = |pointer: egui::Pos2| {
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(400.0, 600.0),
                        )),
                        time: Some(time),
                        events: vec![Event::PointerMoved(pointer)],
                        ..Default::default()
                    },
                    |ui| {
                        use_control_style(ui);
                        if time == 0.0 {
                            let button = ui.make_persistent_id(egui::IdSalt::new("choices"));
                            egui::Popup::open_id(ui.ctx(), button.with("popup"));
                        }
                        choices(
                            ui,
                            "choices",
                            &mut method,
                            RenameMethod::ALL,
                            RenameMethod::display_name,
                        );
                    },
                );
                time += 0.1;
                let scrollbar = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .any(|(_, node)| node.role() == egui::accesskit::Role::ScrollBar);
                let rows: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        Shape::Text(text) if names.iter().any(|n| n == text.galley.text()) => {
                            Some(text.pos)
                        }
                        _ => None,
                    })
                    .collect();
                (rows, scrollbar)
            };
            let away = egui::pos2(390.0, 590.0);
            let mut resting = vec![];
            for _ in 0..8 {
                resting = frame(away).0;
            }
            // The closed control repeats the selected name above the rows.
            assert_eq!(resting.len(), names.len() + 1, "popup must be open");
            for row in &resting[1..] {
                for _ in 0..4 {
                    let (rows, scrollbar) = frame(*row + egui::vec2(4.0, 4.0));
                    assert_eq!(rows, resting, "{mode:?} at {text_scale}");
                    assert!(!scrollbar, "{mode:?} at {text_scale}");
                }
            }
        }
    }
}
