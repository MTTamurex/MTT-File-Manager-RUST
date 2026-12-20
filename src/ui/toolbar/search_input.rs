use super::ToolbarAction;
use crate::ui::components::inline_rename::add_text_context_menu;
use eframe::egui;

/// Search renders before the address editor. A later mouse press must not
/// transfer an earlier Enter or Escape to the search box.
pub(super) fn address_finishes_first(
    ui: &egui::Ui,
    address_id: egui::Id,
    search_rect: egui::Rect,
) -> bool {
    if !ui.memory(|m| {
        m.has_focus(address_id) || (m.had_focus_last_frame(address_id) && m.focused().is_none())
    }) {
        return false;
    }
    ui.input(|input| {
        let mut finished = false;
        for event in &input.events {
            match event {
                egui::Event::Key {
                    key: egui::Key::Enter | egui::Key::Escape,
                    modifiers,
                    pressed: true,
                    ..
                } if modifiers.matches_logically(egui::Modifiers::NONE) => finished = true,
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    ..
                } => return finished && search_rect.contains(*pos),
                _ => {}
            }
        }
        false
    })
}

pub(super) fn action(
    ui: &mut egui::Ui,
    response: &egui::Response,
    query: &mut String,
    address_owns_keys: bool,
) -> Option<ToolbarAction> {
    let menu = add_text_context_menu(ui, response, query, false);
    // Enter may arrive in the same frame as the click that focuses search.
    // egui's lost_focus spans two frames after Ctrl+L. Only the field that
    // just owned focus may handle a key that released it.
    let owns_keys = !address_owns_keys
        && !menu.menu_active
        && (response.has_focus()
            || ui.memory(|memory| memory.had_focus_last_frame(response.id))
            || response.clicked()
            || response.is_pointer_button_down_on());
    let submit =
        owns_keys && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let clear = owns_keys
        && !query.is_empty()
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if clear {
        query.clear();
    }
    if clear || response.changed() || menu.text_changed {
        Some(ToolbarAction::Search(query.clone()))
    } else {
        submit.then_some(ToolbarAction::SubmitSearch)
    }
}
