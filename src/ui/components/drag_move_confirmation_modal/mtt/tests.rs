use super::*;
use crate::app::operations::navigation::keyboard::{
    process_grid_keyboard_input, process_list_keyboard_input,
};
use crate::ui::components::settings_ui::context_with_icon_font;
use egui::{Event, Key, Modifiers};

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn release(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn move_scrollbars_follow_the_current_selection_and_viewport_and_clear_the_buttons() {
    use egui::accesskit::Role;

    for (zoom, text_scale) in [(1., 1.), (1.25, 1.15), (2., 1.5)] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::ui::interface_scale::apply(&ctx, zoom);
        theme::apply_scroll_style(&ctx);
        let mut fonts = egui::FontDefinitions::default();
        fonts.families.insert(
            egui::FontFamily::Name("icons".into()),
            fonts.families[&egui::FontFamily::Proportional].clone(),
        );
        crate::ui::fonts::sizing::apply(&mut fonts, text_scale);
        ctx.set_fonts(fonts);
        let mut time = 0.;
        // Reuse the same modal: its cached height must not constrain the next request.
        for (count, height, expected_bars) in [
            (1, 720., 0),
            (5, 720., 0),
            (40, 720., 1), // Only the selection scrolls.
            (40, 260., 2),
            (1, 220., 1), // Only the dialog scrolls.
            (1, 720., 0),
        ] {
            let pending = PendingDragMoveConfirmation::new(
                (0..count)
                    .map(|i| format!("C:/source/file-{i}.txt").into())
                    .collect(),
                "C:/target".into(),
                None,
                Default::default(),
            );
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400., height));
            let mut draw = || {
                time += 0.1;
                ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        time: Some(time),
                        ..Default::default()
                    },
                    |_| {
                        show(&ctx, screen.width() - 32., &pending);
                    },
                )
            };
            for _ in 0..6 {
                draw();
            }
            let nodes = draw().platform_output.accesskit_update.unwrap().nodes;
            let bounds = |role| {
                nodes
                    .iter()
                    .filter(move |(_, node)| node.role() == role)
                    .map(|(_, node)| node.bounds().unwrap())
            };
            assert_eq!(
                bounds(Role::ScrollBar).count(),
                expected_bars,
                "zoom={zoom}, count={count}, height={height}"
            );
            assert_eq!(bounds(Role::Button).count(), 2);
            for button in bounds(Role::Button) {
                assert!(
                    button.y0 >= 0. && button.y1 <= f64::from(height),
                    "{button:?}"
                );
                for bar in bounds(Role::ScrollBar) {
                    assert!(
                        bar.y1 <= button.y0 || button.x1 < bar.x0,
                        "button {button:?} overlaps scrollbar {bar:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn drag_dialog_owns_navigation_and_defaults_to_cancel() {
    let ctx = context_with_icon_font();
    let pending = PendingDragMoveConfirmation::new(
        vec!["C:/source/file.txt".into()],
        "C:/target".into(),
        None,
        Default::default(),
    );
    let frame = |events| {
        let mut answer = (false, false);
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960., 720.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                let keyboard = take_keyboard(&ctx);
                for navigation in [
                    process_list_keyboard_input(ui, Some(1), 20, 24., 480., None),
                    process_grid_keyboard_input(ui, Some(1), 20, 3, 96., 480., None),
                ] {
                    assert_eq!(navigation.new_index, None);
                    assert!(!navigation.enter_pressed);
                }
                ctx.input_mut(|input| input.events.extend(keyboard));
                answer = show(&ctx, super::super::MODAL_WIDTH, &pending);
            },
        );
        answer
    };
    // No widget holds focus before the initial frame.
    assert!(
        !frame(vec![
            key(Key::ArrowDown, Modifiers::NONE),
            key(Key::Enter, Modifiers::NONE),
        ])
        .0
    );
    frame(vec![release(Key::Enter)]);
    for _ in 0..4 {
        frame(vec![]);
    }
    assert!(ctx.egui_wants_keyboard_input());
    assert_eq!(frame(vec![key(Key::Enter, Modifiers::NONE)]), (false, true));
    frame(vec![key(Key::Tab, Modifiers::SHIFT)]);
    frame(vec![release(Key::Tab)]);
    // Holding Enter across a focus change cannot authorize the move.
    assert_eq!(
        frame(vec![key(Key::Enter, Modifiers::NONE)]),
        (false, false)
    );
    frame(vec![release(Key::Enter)]);
    for modifiers in [Modifiers::ALT, Modifiers::CTRL, Modifiers::SHIFT] {
        assert_eq!(
            frame(vec![key(Key::Enter, modifiers), release(Key::Enter)]),
            (false, false)
        );
    }
    assert_eq!(frame(vec![key(Key::Enter, Modifiers::NONE)]), (true, false));
    assert_eq!(
        frame(vec![key(Key::Escape, Modifiers::NONE)]),
        (false, true)
    );
    assert!(!ctx.input(|input| input.key_pressed(Key::Escape)));
    assert_eq!(
        frame(vec![key(Key::Escape, Modifiers::NONE)]),
        (false, false)
    );
    let pos = egui::pos2(12., 12.);
    let pointer = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(vec![Event::PointerMoved(pos), pointer(true)]);
    assert_eq!(frame(vec![pointer(false)]), (false, true));
}
