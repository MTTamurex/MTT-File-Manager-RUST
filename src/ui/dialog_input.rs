//! Keyboard handling shared by single-line editors that submit a dialog.
use eframe::egui;

/// Release the editor on dismissal without stealing focus from another layer.
pub(super) fn surrender_focus(ctx: &egui::Context, layer: egui::Id) {
    let focused = ctx.memory(|memory| memory.focused());
    if let Some(response) = focused.and_then(|id| ctx.read_response(id)) {
        if response.layer_id.id == layer {
            response.surrender_focus();
        }
    }
}

pub(super) fn composition_uses_input(events: &[egui::Event], composing: &mut bool) -> bool {
    let mut uses_input = *composing;
    for event in events {
        #[expect(deprecated)] // Windows can still deliver an explicit end-of-composition event.
        match event {
            egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => {
                *composing = !text.is_empty();
                uses_input |= *composing;
            }
            egui::Event::Ime(egui::ImeEvent::Commit(text)) => {
                *composing = false;
                uses_input |= !text.is_empty();
            }
            egui::Event::Ime(egui::ImeEvent::Disabled) => *composing = false,
            _ => {}
        }
    }
    uses_input
}

/// Consume repeats too, so holding Enter cannot submit a different selection.
pub(super) fn consume_enter(input: &mut egui::InputState) -> bool {
    let fresh = input.events.iter().any(|event| {
        matches!(event, egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, modifiers, .. }
            if modifiers.matches_logically(egui::Modifiers::NONE))
    });
    input.consume_key(egui::Modifiers::NONE, egui::Key::Enter) && fresh
}

/// Read before TextEdit so confirming an IME candidate keeps focus and the
/// commit event can still reach the editor, even if Enter arrived first.
pub(super) fn submit_on_enter(
    ui: &egui::Ui,
    id: egui::Id,
    opening: bool,
    composing: &mut bool,
) -> bool {
    if opening {
        egui::text_edit::TextEditState::default().store(ui.ctx(), id);
        *composing = false;
    }
    if !ui.memory(|memory| memory.has_focus(id)) {
        *composing = false;
        return false;
    }
    ui.input_mut(|input| {
        let ime = composition_uses_input(&input.events, composing);
        consume_enter(input) && !ime
    })
}
