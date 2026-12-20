//! Keep a consumed key with its original control until release, including
//! repeats whose modifiers change or which egui-winit converts to text.
use eframe::egui::{self, Context, Event, Id, Key, Modifiers};

fn held_id(viewport: egui::ViewportId) -> Id {
    Id::new(("mtt_operation_keys", viewport))
}

fn reserve(ctx: &Context, keys: impl IntoIterator<Item = Key>) {
    let id = held_id(ctx.viewport_id());
    ctx.data_mut(|data| {
        let held = data.get_temp_mut_or_default::<Vec<Key>>(id);
        for key in keys {
            if !held.contains(&key) {
                held.push(key);
            }
        }
    });
}

pub(super) fn reserve_until_release(ctx: &Context, key: Key) {
    if ctx.input(|input| input.key_down(key)) {
        reserve(ctx, [key]);
    }
}

pub(super) fn reserve_activation_keys(ctx: &Context) {
    for key in [Key::Enter, Key::Space] {
        reserve_until_release(ctx, key);
    }
}

/// A repeat after a dialog closes can open a file or act on the selection.
pub(crate) fn reserve_on_dismissal(ctx: &Context) {
    let (mut keys, focused) = ctx.input(|input| {
        (
            input.keys_down.clone(),
            input.viewport().focused.unwrap_or(false),
        )
    });
    if focused {
        // egui-winit converts clipboard shortcuts (including Shift+Delete)
        // into clipboard events instead of reporting their key presses.
        for (vk, key) in [
            (0x43, Key::C),
            (0x56, Key::V),
            (0x58, Key::X),
            (0x2D, Key::Insert),
            (0x2E, Key::Delete),
        ] {
            if crate::infrastructure::windows::is_virtual_key_down(vk) {
                keys.insert(key);
            }
        }
    }
    reserve(ctx, keys);
}

/// Native key polling bypasses the event filter used by egui widgets.
pub(super) fn key_reserved(ctx: &Context, key: Key) -> bool {
    let id = held_id(ctx.viewport_id());
    ctx.data(|data| {
        data.get_temp::<Vec<Key>>(id)
            .is_some_and(|keys| keys.contains(&key))
    })
}

pub(super) fn filter_raw(ctx: &Context, input: &mut egui::RawInput, block_activation: bool) {
    let id = held_id(input.viewport_id);
    ctx.data_mut(|data| {
        let held = data.get_temp_mut_or_default::<Vec<Key>>(id);
        if !block_activation && held.is_empty() {
            return;
        }
        filter_events(&mut input.events, held, |key, _, _| {
            block_activation && matches!(key, Key::Enter | Key::Space)
        });
        if block_activation {
            input
                .events
                .retain(|event| !matches!(event, Event::Text(text) if text == " "));
        }
        if !input.focused {
            held.clear();
        }
    });
}

/// A release and a fresh press can arrive together, so the final keys_down
/// set alone cannot tell us which keys still belong to a shortcut.
pub(super) fn consume_key_presses(
    ctx: &Context,
    consume: impl FnMut(Key, Modifiers, bool) -> bool,
) {
    let mut held = Vec::new();
    let cancel_focus = ctx.input_mut(|input| filter_events(&mut input.events, &mut held, consume));
    if cancel_focus {
        // egui scheduled traversal from the raw events at begin_pass.
        ctx.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    }
    if !held.is_empty() {
        reserve(ctx, held);
    }
}

fn filter_events(
    events: &mut Vec<Event>,
    held: &mut Vec<Key>,
    mut consume: impl FnMut(Key, Modifiers, bool) -> bool,
) -> bool {
    let mut skip_text = false;
    let mut cancel_focus = false;
    events.retain(|event| {
        // On a non-Latin layout the physical key and the text can differ.
        if std::mem::take(&mut skip_text) && matches!(event, Event::Text(_)) {
            return false;
        }
        match event {
            Event::Key {
                key,
                pressed: true,
                modifiers,
                repeat,
                ..
            } => {
                if !held.contains(key) && consume(*key, *modifiers, *repeat) {
                    held.push(*key);
                }
                let blocked = held.contains(key);
                // The last navigation key determines egui's pending focus move.
                let moves_focus = match key {
                    Key::Tab => modifiers.is_none() || modifiers.shift_only(),
                    Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight => {
                        modifiers.is_none()
                    }
                    _ => false,
                };
                if moves_focus {
                    cancel_focus = blocked;
                }
                // Punctuation, digits and letters are contiguous in egui::Key.
                skip_text = blocked
                    && !(modifiers.ctrl || modifiers.command || modifiers.mac_cmd)
                    && ((Key::Colon..=Key::Z).contains(key) || *key == Key::IntlBackslash);
                !blocked
            }
            Event::Key {
                key,
                pressed: false,
                ..
            } => {
                held.retain(|held_key| held_key != key);
                true
            }
            Event::Text(text) if text.len() == 1 && !held.is_empty() => {
                Key::from_name(text).is_none_or(|key| !held.contains(&key))
            }
            // Clipboard events carry no modifiers. The batch's final
            // modifiers may have changed since the shortcut was pressed.
            Event::Copy => !held.contains(&Key::C) && !held.contains(&Key::Insert),
            Event::Paste(_) => !held.contains(&Key::V) && !held.contains(&Key::Insert),
            Event::Cut => !held.contains(&Key::X) && !held.contains(&Key::Delete),
            Event::WindowFocused(false) => {
                held.clear();
                true
            }
            _ => true,
        }
    });
    cancel_focus
}
