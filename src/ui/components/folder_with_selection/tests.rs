use super::*;
use egui::{Context, Event, Id, Key, Modifiers};
use std::sync::mpsc;

fn press(key: Key) -> Event {
    Event::Key {
        key,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
        physical_key: None,
    }
}

fn frame(ctx: &Context, dialog: &mut Dialog, events: Vec<Event>) -> (Action, egui::FullOutput) {
    let mut action = Action::Wait;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(460.0, 300.0),
        )),
        events,
        ..Default::default()
    };
    let output = ctx.run_ui(input, |_| {
        action = dialog.show(ctx, Id::new("folder_with_selection"));
    });
    (action, output)
}

fn open() -> (Context, Dialog) {
    let ctx = Context::default();
    let mut dialog = Dialog::new(&[r"C:\Folder\file.txt".into(), r"C:\Folder\other.txt".into()]);
    for _ in 0..3 {
        assert_eq!(frame(&ctx, &mut dialog, vec![]).0, Action::Wait);
    }
    (ctx, dialog)
}

#[test]
fn escape_cancels_the_original_selection_without_submitting() {
    let (ctx, mut dialog) = open();
    let selection = dialog.paths.clone();
    let (action, _) = frame(&ctx, &mut dialog, vec![Event::Text("Folder".to_owned())]);
    assert_eq!(action, Action::Wait);
    assert_eq!(dialog.name, "Folder");
    assert_eq!(
        frame(&ctx, &mut dialog, vec![press(Key::Escape)]).0,
        Action::Close
    );
    assert_eq!(dialog.paths, selection);
    assert!(dialog.pending.is_none());
}

#[test]
fn enter_requires_a_valid_name_and_an_explicit_press() {
    for (name, expected) in [
        ("", Action::Wait),
        ("bad?", Action::Wait),
        ("New", Action::Submit),
    ] {
        let (ctx, mut dialog) = open();
        // egui derives repeats from the previous frame's held keys.
        assert_eq!(
            frame(&ctx, &mut dialog, vec![press(Key::Enter)]).0,
            Action::Wait
        );
        frame(&ctx, &mut dialog, vec![Event::Text(name.to_owned())]);
        assert_eq!(
            frame(&ctx, &mut dialog, vec![press(Key::Enter)]).0,
            Action::Wait
        );
        let mut release = press(Key::Enter);
        if let Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        frame(&ctx, &mut dialog, vec![release]);
        assert_eq!(
            frame(&ctx, &mut dialog, vec![press(Key::Enter)]).0,
            expected
        );
    }
}

#[test]
fn ime_confirmation_does_not_start_the_move() {
    let (ctx, mut dialog) = open();
    frame(&ctx, &mut dialog, vec![Event::Text("Group".to_owned())]);
    let events = vec![
        press(Key::Enter),
        Event::Ime(egui::ImeEvent::Commit("一".to_owned())),
    ];
    assert_eq!(frame(&ctx, &mut dialog, events).0, Action::Wait);
}

#[test]
fn name_conflict_keeps_text_and_focus_for_a_retry() {
    let (ctx, mut dialog) = open();
    dialog.name = "Folder".to_owned();
    let (tx, rx) = mpsc::channel();
    dialog.pending = Some(rx);
    assert_eq!(
        frame(&ctx, &mut dialog, vec![press(Key::Enter)]).0,
        Action::Wait
    );
    tx.send(Err("occupied".to_owned())).unwrap();
    assert_eq!(frame(&ctx, &mut dialog, vec![]).0, Action::Wait);
    assert_eq!(dialog.error.as_deref(), Some("occupied"));
    assert_eq!(dialog.name, "Folder");
    frame(&ctx, &mut dialog, vec![Event::Text("2".to_owned())]);
    assert!(dialog.error.is_none());
    assert_eq!(dialog.name, "Folder2");
    let (tx, rx) = mpsc::channel();
    dialog.pending = Some(rx);
    tx.send(Ok(())).unwrap();
    assert_eq!(frame(&ctx, &mut dialog, vec![]).0, Action::Close);
}

#[test]
fn cancel_and_create_buttons_in_a_small_window_are_clickable() {
    for (label, expected) in [
        (t!("tabs.save_group_cancel"), Action::Close),
        (t!("operations.create_and_move"), Action::Submit),
    ] {
        let (ctx, mut dialog) = open();
        dialog.name = "Folder".into();
        let (_, output) = frame(&ctx, &mut dialog, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(shape.shape.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("visible button");
        let click = |pressed| {
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                },
            ]
        };
        frame(&ctx, &mut dialog, click(true));
        assert_eq!(frame(&ctx, &mut dialog, click(false)).0, expected);
    }
}
