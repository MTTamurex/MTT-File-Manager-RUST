use super::{set_cursor, AddressBar};
use eframe::egui::{self, Event, Key};

#[derive(Default)]
pub(super) struct CompletionKeys {
    pub before_edit: Vec<Key>,
    pub after_edit: Vec<Key>,
    pub deferred: Vec<Event>,
    pub moved: bool,
}

impl AddressBar<'_> {
    /// Keep TextEdit responsible for typing, selection, paste and undo. Reserve
    /// navigation now, but apply it only after any edits that preceded it.
    pub(super) fn take_completion_keys(&mut self, ui: &egui::Ui, id: egui::Id) -> CompletionKeys {
        let mut keys = CompletionKeys::default();
        let deferred = std::mem::take(&mut self.suggestions.deferred_input);
        if !ui.memory(|m| m.has_focus(id)) {
            self.suggestions.pending_tab = false;
            return keys;
        }
        let has_matches = self.suggestions.len() > 0;
        let loading = self.suggestions.is_loading();
        let mut editing = false;
        let mut finished = false;
        ui.input_mut(|input| {
            if !deferred.is_empty() {
                input.events.splice(..0, deferred);
            }
            input.events.retain(|event| match event {
                Event::Key { pressed: true, .. } if !keys.deferred.is_empty() => {
                    keys.deferred.push(event.clone());
                    false
                }
                Event::Key {
                    key: Key::Enter | Key::Escape,
                    pressed: true,
                    ..
                } => {
                    finished = true;
                    true
                }
                Event::Key {
                    key: key @ (Key::ArrowUp | Key::ArrowDown | Key::Tab),
                    modifiers,
                    pressed: true,
                    ..
                } if !modifiers.any()
                    && (has_matches || editing || (loading && *key == Key::Tab)) =>
                {
                    if !finished {
                        keys.moved |= *key != Key::Tab;
                        if editing {
                            keys.after_edit.push(*key);
                        } else {
                            keys.before_edit.push(*key);
                        }
                    }
                    false
                }
                Event::Text(_)
                | Event::Paste(_)
                | Event::Copy
                | Event::Cut
                | Event::Ime(_)
                | Event::Key { pressed: true, .. } => {
                    editing = true;
                    // TextEdit runs once per pass. In "text, Tab, more text",
                    // the final edit must start at the newly completed caret.
                    if keys.after_edit.is_empty() {
                        true
                    } else {
                        keys.deferred.push(event.clone());
                        false
                    }
                }
                _ => true,
            });
        });
        // A delayed Tab belongs only to the prefix that requested it. Let a
        // newer edit win even if it arrives in the same frame as the listing.
        if !loading && self.suggestions.pending_tab {
            self.suggestions.pending_tab = false;
            if has_matches && !editing {
                keys.before_edit.insert(0, Key::Tab);
            }
        }
        if !keys.before_edit.is_empty() || !keys.after_edit.is_empty() {
            // egui schedules focus traversal before widgets consume events.
            ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        }
        keys
    }

    pub(super) fn apply_keys(&mut self, ui: &egui::Ui, id: egui::Id, keys: Vec<Key>) {
        if self.suggestions.is_loading() {
            self.suggestions.pending_tab |= keys.contains(&Key::Tab);
            return;
        }
        for key in keys {
            if self.suggestions.len() == 0 {
                break;
            }
            if key == Key::Tab {
                self.suggestions.complete(self.input);
                set_cursor(ui.ctx(), id, self.input, false);
            } else {
                self.suggestions.move_selection(key == Key::ArrowUp);
            }
        }
    }
}
