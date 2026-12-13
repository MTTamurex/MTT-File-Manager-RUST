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
    /// Step to the previous/next category chip.
    pub left: bool,
    pub right: bool,
    pub run: bool,
    pub close: bool,
    pub focused: Option<egui::Id>,
}

impl Keys {
    pub fn activates(&self, response: &egui::Response) -> bool {
        response.clicked() || (self.run && response.enabled() && self.focused == Some(response.id))
    }
}

/// Who owns ←/→: the caret of a non-empty query keeps them; an empty query or a focused
/// category chip turns them into category steps.
pub(super) fn read(ctx: &egui::Context, search_composing: &mut bool, query_empty: bool) -> Keys {
    let focused = ctx.memory(|memory| memory.focused());
    let categories_focused = super::categories::chip_focused(focused);
    let search_focused = focused == Some(super::input_id());
    if !search_focused {
        *search_composing = false;
    }
    let keys = ctx.input_mut(|input| {
        // A held Enter must not confirm a replacement command after the list changes.
        let fresh_enter = input.events.iter().any(|event| {
            matches!(event, egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, modifiers, .. }
                if modifiers.matches_logically(egui::Modifiers::NONE))
        });
        let composing = search_focused && composition_uses_input(&input.events, search_composing);
        let enter = input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
        let steps_categories =
            categories_focused || (search_focused && query_empty && !composing);
        let mut step = |key| steps_categories && input.consume_key(egui::Modifiers::NONE, key);
        let (left, right) = (step(egui::Key::ArrowLeft), step(egui::Key::ArrowRight));
        Keys {
            up: input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) && !composing,
            down: input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) && !composing,
            left,
            right,
            run: enter && fresh_enter && !composing,
            close: input.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
            focused,
        }
    });
    if keys.up || keys.down || keys.left || keys.right {
        // egui already read the raw arrow and would move focus to the neighbouring widget
        // after this pass, pulling it out of the field or chip that handled the arrow.
        ctx.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    }
    keys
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
