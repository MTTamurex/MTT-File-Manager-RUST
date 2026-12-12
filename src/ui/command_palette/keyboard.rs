use eframe::egui;

pub(crate) fn consume_toggle(
    shortcuts: &crate::app::shortcuts::ShortcutBindings,
    ctx: &egui::Context,
) -> bool {
    use crate::app::shortcuts::{ShortcutAction, ShortcutBinding};
    let binding = shortcuts.get(ShortcutAction::CommandPalette);
    let fresh_press = ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(event, egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. }
                if ShortcutBinding::from_modifiers(*key, *modifiers) == binding)
        })
    });
    shortcuts.consume_triggered(ShortcutAction::CommandPalette, ctx) && fresh_press
}

pub(super) struct Keys {
    pub up: bool,
    pub down: bool,
    pub run: bool,
    pub close: bool,
    pub focused: Option<egui::Id>,
}

impl Keys {
    pub fn activates(&self, response: &egui::Response) -> bool {
        response.clicked() || (self.run && response.enabled() && self.focused == Some(response.id))
    }
}

pub(super) fn read(ctx: &egui::Context, search_composing: &mut bool) -> Keys {
    let focused = ctx.memory(|memory| memory.focused());
    let search_focused = focused == Some(super::input_id());
    if !search_focused {
        *search_composing = false;
    }
    ctx.input_mut(|input| {
        // A held Enter must not confirm a replacement command after the list changes.
        let fresh_enter = input.events.iter().any(|event| {
            matches!(event, egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, modifiers, .. }
                if modifiers.matches_logically(egui::Modifiers::NONE))
        });
        let composing = search_focused && composition_uses_input(&input.events, search_composing);
        let enter = input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
        Keys {
            up: input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) && !composing,
            down: input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) && !composing,
            run: enter && fresh_enter && !composing,
            close: input.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
            focused,
        }
    })
}

fn composition_uses_input(events: &[egui::Event], composing: &mut bool) -> bool {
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
