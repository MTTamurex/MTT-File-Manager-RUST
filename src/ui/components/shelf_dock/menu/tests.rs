use super::*;
use crate::app::shortcuts::{ShortcutAction, ShortcutBindings};
use crate::ui::components::copy_progress_panel::filter_held_keys;
use crate::ui::components::settings_ui::context_with_icon_font;
use crate::ui::components::shelf_dock::status_button::{self, ShelfButton};
use crate::ui::held_keys::key_reserved;
use egui::{Event, Key, Modifiers, PointerButton, RawInput};

fn key(key: Key, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn shelf_menus_block_file_shortcuts_from_opening_click_until_key_release() {
    for scope in [ShelfScope::All, ShelfScope::SelectionOrAll] {
        let ctx = context_with_icon_font();
        let shortcuts = ShortcutBindings::default();
        let slot = egui::Rect::from_center_size(egui::pos2(240., 200.), egui::vec2(480., 24.));
        let click = |pressed| Event::PointerButton {
            pos: slot.center(),
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let frame = |events, modifiers, expect_blocked| {
            let mut input = RawInput {
                events,
                modifiers,
                ..Default::default()
            };
            filter_held_keys(&ctx, &mut input);
            let mut delete = false;
            let _ = ctx.run_ui(input, |ui| {
                // Match the application order without dispatching file operations.
                let blocked = block_panel_shortcuts(&ctx);
                assert_eq!(blocked, expect_blocked);
                let permanent = shortcuts.is_triggered(ShortcutAction::DeletePermanently, &ctx);
                if modifiers.shift {
                    assert!(
                        permanent,
                        "the Windows Cut event must reach the shortcut check"
                    );
                }
                delete |=
                    !blocked && (permanent || shortcuts.is_triggered(ShortcutAction::Delete, &ctx));
                let command = match scope {
                    ShelfScope::All => {
                        let button = ShelfButton {
                            count: 3,
                            open: false,
                            dragging_in: false,
                        };
                        let (response, _) = status_button::render(ui, slot, button);
                        button.context_menu(&response, || true)
                    }
                    ShelfScope::SelectionOrAll => {
                        let response = ui.interact(
                            slot,
                            egui::Id::new(HEADER_ID),
                            egui::Sense::click_and_drag(),
                        );
                        show(&response, 3, scope, || true)
                    }
                };
                assert!(command.is_none());
                if blocked {
                    assert!(!ui.input(|i| i.key_pressed(Key::Enter)));
                    assert!(!shortcuts.is_triggered(ShortcutAction::Delete, &ctx));
                    assert!(!shortcuts.is_triggered(ShortcutAction::DeletePermanently, &ctx));
                }
            });
            delete
        };
        frame(vec![], Modifiers::NONE, false);
        frame(
            vec![Event::PointerMoved(slot.center()), click(true)],
            Modifiers::NONE,
            false,
        );
        assert!(!frame(
            vec![click(false), key(Key::Delete, true)],
            Modifiers::NONE,
            true
        ));
        assert!(egui::Popup::is_any_open(&ctx));
        assert!(key_reserved(&ctx, Key::Delete));
        assert!(!frame(
            vec![key(Key::Delete, false), Event::Cut, key(Key::Enter, true)],
            Modifiers::SHIFT,
            true
        ));
        assert!(!frame(
            vec![key(Key::Delete, true), key(Key::Escape, true)],
            Modifiers::NONE,
            true
        ));
        assert!(!egui::Popup::is_any_open(&ctx));
        assert!(key_reserved(&ctx, Key::Delete));
        assert!(!frame(vec![key(Key::Delete, true)], Modifiers::NONE, false));
        assert!(frame(
            vec![key(Key::Delete, false), key(Key::Delete, true)],
            Modifiers::NONE,
            false
        ));
        assert!(!key_reserved(&ctx, Key::Delete));
    }
}

#[test]
fn unrelated_popups_do_not_activate_the_shelf_guard() {
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(RawInput::default(), |ui| {
        ui.interact(
            ui.max_rect(),
            egui::Id::new(STATUS_BUTTON_ID),
            egui::Sense::click(),
        );
        egui::Popup::open_id(&ctx, egui::Id::new("other_menu"));
        assert!(!block_panel_shortcuts(&ctx));
    });
}
