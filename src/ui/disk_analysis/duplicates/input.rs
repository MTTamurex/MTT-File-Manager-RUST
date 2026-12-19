//! Input shared by the results panel and the comparison window.
use eframe::egui::{style::ScrollAnimation, Event, Id, Key, PointerButton, Response, Ui};

pub(super) fn reveal_focus(response: &Response) {
    if !response.interact_rect.contains_rect(response.rect) && response.gained_focus() {
        response.scroll_to_me_animation(None, ScrollAnimation::none());
    }
}

pub(super) fn pointer_inside(response: &Response) -> bool {
    response
        .interact_pointer_pos()
        .is_some_and(|pos| response.interact_rect.contains(pos))
}

pub(super) fn activated(response: &Response) -> bool {
    reveal_focus(response);
    if !response.clicked() {
        return false;
    }
    // egui uses last frame's hit targets. A panel resize, scroll or new
    // metadata can move a control between the press and the release.
    if response.clicked_by(PointerButton::Primary) {
        return pointer_inside(response);
    }
    // A focused action may have scrolled out of sight. Reveal it before
    // accepting another keyboard or accessibility activation.
    let center = response.rect.center();
    if !response.interact_rect.contains(center) {
        response.scroll_to_me_animation(None, ScrollAnimation::none());
        return false;
    }
    // The non-modal comparison can cover a focused control in the panel.
    let global = response
        .ctx
        .layer_transform_to_global(response.layer_id)
        .unwrap_or_default()
        * center;
    if response.ctx.layer_id_at(global) != Some(response.layer_id) {
        return false;
    }
    // A held key or Tab+Enter must not activate a newly revealed action.
    // Accessibility clicks have no matching key event.
    let keyboard = response.ctx.input(|input| {
        input.events.iter().find_map(|event| match event {
            Event::Key {
                key: Key::Enter | Key::Space,
                pressed: true,
                repeat,
                ..
            } => Some(!repeat && !input.key_pressed(Key::Tab)),
            _ => None,
        })
    });
    keyboard
        .is_none_or(|fresh| fresh && response.ctx.memory(|m| m.had_focus_last_frame(response.id)))
}

pub(super) fn option_chosen(ui: &Ui, option: &Response, selector: Id) -> bool {
    if !activated(option) {
        return false;
    }
    // ComboBox automatically closes on pointer clicks only.
    if !option.clicked_by(PointerButton::Primary) {
        ui.close();
        ui.memory_mut(|m| m.request_focus(selector));
    }
    true
}
