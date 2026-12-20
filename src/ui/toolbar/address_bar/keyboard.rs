use super::{editor::EditHistory, AddressBar, EditOrigin};
use eframe::egui::{self, Event, Key};

#[derive(Default)]
pub(super) struct CompletionKeys {
    pub before_edit: Vec<Key>,
    pub after_edit: Vec<Key>,
    pub deferred: Vec<Event>,
    pub cancel_pending: bool,
    pub inserted_text: bool,
    pub moved: bool,
    pub released_before_finish: bool,
}

impl AddressBar<'_> {
    /// TextEdit handles typing, selection and paste. Apply history and
    /// suggestion keys in order on the appropriate side of those edits.
    pub(super) fn take_completion_keys(
        &mut self,
        ui: &egui::Ui,
        id: egui::Id,
        popup_pressed: bool,
    ) -> CompletionKeys {
        let mut keys = CompletionKeys::default();
        let deferred = std::mem::take(&mut self.suggestions.deferred_input);
        // egui releases focus at the start of a frame containing Escape, before
        // TextEdit has processed any typing that preceded it.
        if ui.input(|i| i.key_pressed(Key::Escape))
            && ui.memory(|m| m.had_focus_last_frame(id) && m.focused().is_none())
        {
            ui.memory_mut(|m| m.request_focus(id));
        }
        if !ui.memory(|m| m.has_focus(id)) {
            self.suggestions.pending_keys.clear();
            return keys;
        }
        let has_matches = self.suggestions.len() > 0;
        let loading = self.suggestions.is_loading();
        let mut editing = false;
        let mut history_key = false;
        let mut finish = None;
        let mut defer_edits = false;
        ui.input_mut(|input| {
            if !deferred.is_empty() {
                input.events.splice(..0, deferred);
            }
            input.events.retain(|event| match event {
                Event::PointerButton { pressed: true, .. } if finish.is_none() => {
                    // A click cancels earlier queued keys. A later Tab in this
                    // pass belongs to the editor after the caret has moved.
                    editing = true;
                    true
                }
                Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    ..
                } if finish.is_none() => {
                    keys.released_before_finish = true;
                    // Validate the clicked row before applying any later
                    // edits. Replay them only if the editor stays open.
                    defer_edits = popup_pressed;
                    true
                }
                Event::Key { pressed: true, .. }
                    if finish.is_none() && !keys.deferred.is_empty() =>
                {
                    keys.deferred.push(event.clone());
                    false
                }
                Event::Key {
                    key: key @ (Key::Enter | Key::Escape),
                    modifiers,
                    pressed: true,
                    ..
                } => {
                    // Keep only the first confirmation or cancellation for
                    // TextEdit. Other presses must not reach the file view
                    // after the editor releases focus.
                    if finish.is_some() || !modifiers.matches_logically(egui::Modifiers::NONE) {
                        return false;
                    }
                    finish = Some(*key);
                    true
                }
                Event::Key {
                    key: key @ (Key::Z | Key::Y),
                    modifiers,
                    pressed: true,
                    ..
                } if finish.is_none()
                    && !defer_edits
                    && modifiers.matches_logically(egui::Modifiers::COMMAND) =>
                {
                    // TextEdit also accepts Ctrl+Shift+Z for redo.
                    let key = if modifiers.shift { Key::Y } else { *key };
                    history_key = true;
                    if editing {
                        keys.after_edit.push(key);
                    } else {
                        keys.before_edit.push(key);
                    }
                    false
                }
                Event::Key {
                    key: key @ (Key::ArrowUp | Key::ArrowDown | Key::Tab),
                    modifiers,
                    pressed: true,
                    ..
                } if finish.is_none()
                    && !defer_edits
                    && !modifiers.any()
                    && (*key == Key::Tab || has_matches || editing || history_key || loading) =>
                {
                    keys.moved |= *key != Key::Tab;
                    if editing {
                        keys.after_edit.push(*key);
                    } else {
                        keys.before_edit.push(*key);
                    }
                    false
                }
                Event::Text(_)
                | Event::Paste(_)
                | Event::Copy
                | Event::Cut
                | Event::Ime(_)
                | Event::Key { pressed: true, .. } => {
                    // TextEdit runs once per pass. Resume typing after Tab,
                    // Escape or a blocked Enter only if the editor stays open.
                    if finish.is_none() && !defer_edits && keys.after_edit.is_empty() {
                        editing = true;
                        keys.inserted_text |=
                            matches!(event, Event::Text(_) | Event::Paste(_) | Event::Ime(_));
                        true
                    } else {
                        keys.deferred.push(event.clone());
                        false
                    }
                }
                _ => true,
            });
        });
        if !keys.before_edit.is_empty() || !keys.after_edit.is_empty() || !keys.deferred.is_empty()
        {
            // egui schedules focus traversal before widgets consume events.
            ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        }
        // Replay arrows and Tab in order, only for the original prefix. Enter
        // is never queued: a background result must not open an item by itself.
        keys.cancel_pending = editing || finish == Some(Key::Escape);
        if !keys.cancel_pending
            && !history_key
            && !loading
            && !self.suggestions.pending_keys.is_empty()
        {
            let pending = std::mem::take(&mut self.suggestions.pending_keys);
            if has_matches {
                keys.before_edit.splice(..0, pending);
            }
        }
        keys
    }

    pub(super) fn apply_keys(
        &mut self,
        ui: &egui::Ui,
        id: egui::Id,
        history: &mut EditHistory,
        keys: Vec<Key>,
    ) -> Option<EditOrigin> {
        let mut restored = None;
        for key in keys {
            if matches!(key, Key::Z | Key::Y) {
                self.suggestions.pending_keys.clear();
                if let Some(edit) = self.restore_edit(ui.ctx(), id, history, key == Key::Y) {
                    restored = Some(edit);
                }
            } else if self.suggestions.is_loading() {
                self.suggestions.pending_keys.push(key);
            } else if self.suggestions.len() > 0 {
                if key == Key::Tab {
                    self.complete(ui.ctx(), id, history);
                } else {
                    self.suggestions.move_selection(key == Key::ArrowUp);
                }
            }
        }
        restored
    }
}

/// TextEdit reads cursor keys without consuming them. Once it gives up focus,
/// the file view would process the same keys again in this pass.
pub(super) fn consume_cursor_keys(ui: &egui::Ui) {
    ui.input_mut(|input| {
        input.events.retain(|event| {
            !matches!(
                event,
                Event::Key {
                    key: Key::ArrowLeft
                        | Key::ArrowRight
                        | Key::ArrowUp
                        | Key::ArrowDown
                        | Key::PageUp
                        | Key::PageDown,
                    pressed: true,
                    ..
                }
            )
        });
    });
}
