use super::*;
use crate::app::shelf_state::ShelfTransferKind;
use crate::ui::components::settings_ui::context_with_icon_font;
use egui::{Event, PointerButton, RawInput};

fn choose(count: usize, has_destination: bool, label: &str) -> Option<ShelfAction> {
    let ctx = context_with_icon_font();
    let button = ShelfButton {
        count,
        open: false,
        dragging_in: false,
    };
    let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 240.0));
    let slot = Rect::from_min_max(egui::pos2(0.0, 216.0), screen.max);
    let mut action = None;
    let mut frame = |events| {
        ctx.run_ui(
            RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ui| {
                let (response, click) = render(ui, slot, button);
                assert_eq!(click, None, "the menu must leave the dock closed");
                if let Some(command) = button.context_menu(&response, || has_destination) {
                    assert!(action.replace(command).is_none());
                }
            },
        )
    };
    let pointer = |pos, button, pressed| {
        vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    frame(vec![]);
    for pressed in [true, false] {
        frame(pointer(slot.center(), PointerButton::Secondary, pressed));
    }
    let menu = frame(vec![]);
    assert!(egui::Popup::is_any_open(&ctx));
    let position = menu
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == t!(label) => {
                Some(shape.shape.visual_bounding_rect().center())
            }
            _ => None,
        })
        .expect("the command should be visible");
    for pressed in [true, false] {
        frame(pointer(position, PointerButton::Primary, pressed));
    }
    if action.is_some() {
        assert!(!egui::Popup::is_any_open(&ctx));
    }
    action
}

#[test]
fn right_click_transfers_every_item_without_opening_the_dock() {
    for (label, expected) in [
        ("shelf.copy_all_here", ShelfTransferKind::Copy),
        ("shelf.move_all_here", ShelfTransferKind::Move),
    ] {
        assert!(matches!(
            choose(3, true, label),
            Some(ShelfAction::Transfer(kind, ShelfScope::All)) if kind == expected
        ));
        assert!(choose(3, false, label).is_none());
        assert!(choose(0, true, label).is_none());
    }
}

#[test]
fn clear_depends_only_on_having_items() {
    assert!(matches!(
        choose(3, false, "shelf.clear"),
        Some(ShelfAction::Clear)
    ));
    assert!(choose(0, true, "shelf.clear").is_none());
}
