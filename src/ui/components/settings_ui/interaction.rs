//! Pointer and keyboard interaction for settings controls.
use crate::ui::components::copy_progress_panel::presentation::reserve_activation_keys;
use eframe::egui::{self, accesskit, response::Flags, Event, FocusDirection, Key, Response};

mod focus;
pub(in crate::ui::components) use focus::prepare_dismissal;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui::components) enum Control {
    Close,
    SidebarItem,
    Switch,
}

fn arrow_step(event: &Event) -> Option<FocusDirection> {
    match event {
        Event::Key {
            pressed: true,
            key,
            modifiers,
            ..
        } if modifiers.is_none() => match key {
            Key::ArrowUp | Key::ArrowLeft => Some(FocusDirection::Previous),
            Key::ArrowDown | Key::ArrowRight => Some(FocusDirection::Next),
            _ => None,
        },
        _ => None,
    }
}

fn tab_step(event: &Event) -> Option<FocusDirection> {
    match event {
        Event::Key {
            key: Key::Tab,
            pressed: true,
            modifiers,
            ..
        } if modifiers.is_none() || modifiers.shift_only() => Some(if modifiers.shift {
            FocusDirection::Previous
        } else {
            FocusDirection::Next
        }),
        _ => None,
    }
}

// egui's spatial focus search still considers disabled files behind a modal.
// Traverse enabled controls in tab order instead.
fn modal_arrow(ui: &egui::Ui, control: Control) -> Option<FocusDirection> {
    let direction = ui.input(|input| input.events.iter().rev().find_map(arrow_step))?;
    if egui::Popup::is_any_open(ui.ctx())
        || ui.memory(|m| m.top_modal_layer().is_none())
        || ui.input(|i| !i.focused || i.key_pressed(Key::Tab))
        // Right from the sidebar uses spatial navigation into the content pane.
        || (control == Control::SidebarItem && ui.input(|i| i.key_pressed(Key::ArrowRight)))
    {
        return None;
    }
    Some(direction)
}

impl Control {
    pub fn allocate(self, ui: &mut egui::Ui, size: egui::Vec2) -> (egui::Rect, Response) {
        // Shift+Tab has taken effect, but registering a widget can move focus again.
        let (enabled, previous) = ui.memory(|memory| {
            (
                ui.is_enabled() && memory.allows_interaction(ui.layer_id()),
                memory.focused(),
            )
        });
        let had_focus = previous == Some(ui.next_auto_id());
        let deferred = enabled && had_focus && focus::take_activation(ui);
        let (rect, mut response, arrow) =
            allocate_with_navigation(ui, size, self, enabled && had_focus, deferred);
        let focus_key = focus::activation_on_focus_request(&response, previous);
        let wrapped_click =
            self == Self::Close && enabled && !had_focus && focus::wrapped_activation(&response);
        let pointer_click = pointer_clicked_inside(&response, enabled);
        // A nearby click can count as a hit in egui, leaving keyboard focus
        // on a control that rejected the click.
        if pointer_click.is_none() && response.clicked_by(egui::PointerButton::Primary) {
            response.surrender_focus();
            response.flags.remove(Flags::CLICKED);
        }
        let activated = if self == Self::Close && (wrapped_click || deferred) {
            // The key that closed the window was in the previous pass.
            ui.input_mut(|input| input.events.clear());
            true
        } else {
            enabled
                && (self.activate(&response, had_focus, focus_key, arrow, pointer_click)
                    || deferred)
        };
        let closing = self == Self::Close && activated;
        if closing && !had_focus && response.has_focus() {
            focus::finish_text_edit(&response, previous);
        }
        if arrow {
            ui.input_mut(|input| input.events.retain(|event| arrow_step(event).is_none()));
        }
        if closing || (enabled && response.gained_focus()) {
            reserve_activation_keys(ui.ctx());
        }
        // The cursor, tooltip and widget_info all read this response.
        let hovered = enabled
            && response
                .hover_pos()
                .is_some_and(|pos| response.interact_rect.contains(pos));
        response.flags.set(Flags::ENABLED, enabled);
        response.flags.set(Flags::HOVERED, hovered);
        if response.clicked() != activated {
            response.flags.remove(Flags::CLICKED);
            response.flags.set(Flags::FAKE_PRIMARY_CLICKED, activated);
        }
        (rect, response)
    }
}

fn allocate_with_navigation(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    control: Control,
    focused: bool,
    deferred: bool,
) -> (egui::Rect, egui::Response, bool) {
    let arrow = if focused {
        modal_arrow(ui, control)
    } else {
        None
    };
    // egui queues Shift+Tab during allocation. Once queued, it would restore
    // focus to the closed window at the start of the following pass.
    let dismiss = focused
        && control == Control::Close
        && (deferred
            || ui.input(|i| {
                i.pointer.primary_clicked()
                    || i.has_accesskit_action_request(ui.next_auto_id(), accesskit::Action::Click)
                    || i.events
                        .iter()
                        .take_while(|event| !navigation_step(event, arrow.is_some()))
                        .any(fresh_activation)
            }));
    // Shift+Tab and Previous take effect a pass late. Reversing immediately
    // would make egui skip the control that had focus in the previous pass.
    let reverse = focused
        && !dismiss
        && !ui.memory(|m| m.had_focus_last_frame(ui.next_auto_id()))
        && arrow.or_else(|| ui.input(|i| i.events.iter().find_map(tab_step)))
            == Some(FocusDirection::Next)
        && !focus::from_close(ui);
    if reverse || dismiss {
        ui.memory_mut(|m| m.move_focus(FocusDirection::None));
    } else if let Some(direction) = arrow {
        ui.memory_mut(|m| m.move_focus(direction));
    }
    let sense = if control == Control::Close {
        // A drag starting on the close button must not move the window.
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::click()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if reverse {
        ui.memory_mut(|m| {
            m.surrender_focus(response.id);
            m.move_focus(FocusDirection::Next);
        });
    }
    (rect, response, arrow.is_some())
}

fn fresh_activation(event: &Event) -> bool {
    // egui synthesizes a click even for shortcuts such as Alt+Enter.
    matches!(
        event,
        Event::Key {
            key: Key::Space | Key::Enter,
            pressed: true,
            repeat: false,
            modifiers,
            ..
        } if modifiers.is_none()
    )
}

fn navigation_step(event: &Event, arrow: bool) -> bool {
    (arrow && arrow_step(event).is_some()) || tab_step(event).is_some()
}

fn activation_event(event: &Event) -> bool {
    match event {
        Event::Key {
            key: Key::Enter | Key::Space,
            pressed: true,
            ..
        } => true,
        Event::Text(text) => text == " ", // winit also sends text for Space.
        _ => false,
    }
}

fn activation_key(
    events: &[Event],
    navigation: Option<usize>,
    had_focus: bool,
    has_focus: bool,
) -> Option<usize> {
    let mut range = match navigation {
        Some(index) if had_focus => 0..index,
        Some(index) if has_focus => index + 1..events.len(),
        None if has_focus => 0..events.len(),
        _ => return None,
    };
    range.find(|&index| fresh_activation(&events[index]))
}

impl Control {
    fn activate(
        self,
        response: &Response,
        had_focus: bool,
        focus_key: focus::FocusKey,
        arrow: bool,
        pointer_click: Option<usize>,
    ) -> bool {
        if !response.clicked()
            && !had_focus
            && !matches!(focus_key, focus::FocusKey::Requested(Some(_)))
        {
            return false;
        }
        let has_focus = response.has_focus();
        let mut defer = false;
        let mut reserve_held = false;
        let pressed = response.ctx.input_mut(|input| {
            let accessible = input.events.iter().position(|event| {
                matches!(event, Event::AccessKitActionRequest(request)
                    if request.action == accesskit::Action::Click
                        && request.target_tree == accesskit::TreeId::ROOT
                        && request.target_node == response.id.accesskit_id())
            });
            let click = pointer_click.into_iter().chain(accessible).min();
            if self != Self::Close && click.is_some() {
                return true;
            }
            let (key, leaving) = match focus_key {
                _ if !input.focused => (None, None),
                focus::FocusKey::Requested(press) => (press, None),
                focus::FocusKey::NoRequest => {
                    let navigation = input
                        .events
                        .iter()
                        .position(|event| navigation_step(event, arrow));
                    let key = activation_key(&input.events, navigation, had_focus, has_focus);
                    (key, navigation.filter(|_| had_focus))
                }
            };
            if self == Self::Close {
                if let Some(index) = click.into_iter().chain(key).min() {
                    // Text fields and shortcut capture read the event list even
                    // in a disabled Ui. Deliver only edits preceding dismissal.
                    input.events.truncate(index);
                    return true;
                }
            }
            reserve_held = key.is_some();
            if let Some(index) = leaving {
                // A forward step hands the next fresh press to a later widget now.
                // Backward traversal retains focus until the following pass.
                let next = input.events[index..].iter().position(fresh_activation);
                defer = has_focus && next.is_some();
                let end = next
                    .filter(|_| !defer)
                    .map_or(input.events.len(), |offset| index + offset);
                reserve_held = end == input.events.len();
                input
                    .events
                    .extract_if(..end, |e| activation_event(e))
                    .for_each(drop);
            }
            key.is_some()
        });
        if reserve_held {
            reserve_activation_keys(&response.ctx);
        }
        if defer {
            focus::defer_activation(response);
        }
        pressed
    }
}

/// Call on every frame, including the press. A pointer release only counts
/// if both ends hit the control, even when it moved between frames.
pub(in crate::ui::components) fn clicked_inside(response: &Response) -> bool {
    let pointer = pointer_clicked_inside(response, response.enabled());
    response.clicked() && (!response.clicked_by(egui::PointerButton::Primary) || pointer.is_some())
}

fn pointer_clicked_inside(response: &Response, enabled: bool) -> Option<usize> {
    let ctx = &response.ctx;
    let id = response.id.with("pressed_inside");
    let (focused, changed) = ctx.input(|input| {
        let pointer = &input.pointer;
        let changed = pointer.primary_pressed()
            || pointer.primary_released()
            || (pointer.primary_down()
                && input
                    .events
                    .iter()
                    .any(|e| matches!(e, Event::PointerGone | Event::WindowFocused(false))));
        (input.focused, changed)
    });
    if !enabled || !focused {
        // A control hidden or blocked mid-press must require a new click.
        ctx.data_mut(|data| data.remove::<()>(id));
        return None;
    }
    if !changed {
        return None;
    }
    // egui also accepts nearby presses and hit-tests the previous layout.
    // Check each end of the click against the bounds at that instant.
    let target = ctx
        .layer_transform_to_global(response.layer_id)
        .unwrap_or_default()
        * response.interact_rect;
    let mut pressed_inside = ctx.data_mut(|data| data.remove_temp::<()>(id).is_some());
    let mut released_inside = None;
    ctx.input(|input| {
        for (index, event) in input.events.iter().enumerate() {
            match event {
                // winit also sends PointerGone *after* a completed tap.
                Event::PointerGone | Event::WindowFocused(false) => pressed_inside = false,
                Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed,
                    pos,
                    ..
                } => {
                    let inside = target.contains(*pos);
                    if !pressed && pressed_inside && inside {
                        released_inside.get_or_insert(index);
                    }
                    pressed_inside = *pressed && inside;
                }
                _ => {}
            }
        }
    });
    if pressed_inside {
        ctx.data_mut(|data| data.insert_temp(id, ()));
    }
    released_inside.filter(|_| response.clicked_by(egui::PointerButton::Primary))
}
