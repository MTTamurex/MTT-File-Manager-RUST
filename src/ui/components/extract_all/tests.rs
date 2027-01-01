use super::*;
use egui::{Context, Event, Key, Modifiers};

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
    let mut icons = SvgIconManager::new();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(460.0, 300.0),
        )),
        events,
        ..Default::default()
    };
    let output = ctx.run_ui(input, |_| {
        action = dialog.show(ctx, &mut icons, egui::Id::new("extract_all_dialog"));
    });
    (action, output)
}

fn open() -> (Context, Dialog) {
    let ctx = Context::default();
    let mut dialog = Dialog::new(Path::new(r"C:\Folder\archive.tar.gz"), ActivePanel::Right);
    for _ in 0..3 {
        assert_eq!(frame(&ctx, &mut dialog, vec![]).0, Action::Wait);
    }
    (ctx, dialog)
}

#[test]
fn enter_uses_the_suggested_destination_without_opening_a_tab_by_default() {
    let (ctx, mut dialog) = open();
    assert_eq!(
        frame(&ctx, &mut dialog, vec![press(Key::Enter)]).0,
        Action::Submit
    );
    let request = dialog.into_request();
    assert_eq!(request.archive, Path::new(r"C:\Folder\archive.tar.gz"));
    assert_eq!(request.dest_folder, Path::new(r"C:\Folder\archive"));
    assert_eq!(request.open_in, None);
}

#[test]
fn initial_selection_can_be_replaced_and_escape_dismisses_the_dialog() {
    let (ctx, mut dialog) = open();
    let path = r"D:\Folder\Output";
    frame(&ctx, &mut dialog, vec![Event::Text(path.to_owned())]);
    assert_eq!(dialog.destination, path);
    assert_eq!(
        frame(&ctx, &mut dialog, vec![press(Key::Escape)]).0,
        Action::Close
    );
}

#[test]
fn enter_cannot_submit_invalid_destinations_or_ime_confirmations() {
    for path in [
        "",
        "folder",
        r"C:\Folder\archive.tar.gz",
        r"C:\Folder\archive.tar.gz\sub",
        r"c:\FOLDER\Archive.TAR.GZ",
        r"\\?\C:\folder\Archive.tar.gz\sub",
    ] {
        let (ctx, mut dialog) = open();
        dialog.destination = path.to_owned();
        assert_eq!(
            frame(&ctx, &mut dialog, vec![press(Key::Enter)]).0,
            Action::Wait
        );
    }
    let (ctx, mut dialog) = open();
    let events = vec![
        press(Key::Enter),
        Event::Ime(egui::ImeEvent::Commit("一".to_owned())),
    ];
    assert_eq!(frame(&ctx, &mut dialog, events).0, Action::Wait);
}

#[test]
fn controls_are_clickable_and_open_in_the_original_panel() {
    let (ctx, mut dialog) = open();
    for (label, expected) in [
        (t!("extract.browse"), Action::Browse),
        (t!("extract.cancel_tooltip"), Action::Close),
        (t!("extract.open_when_done"), Action::Wait),
        (t!("extract.submit"), Action::Submit),
    ] {
        let (_, output) = frame(&ctx, &mut dialog, Vec::new());
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(shape.shape.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing control: {label}"));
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
        assert_eq!(
            frame(&ctx, &mut dialog, click(false)).0,
            expected,
            "{label}"
        );
    }
    assert_eq!(dialog.into_request().open_in, Some(ActivePanel::Right));
}
