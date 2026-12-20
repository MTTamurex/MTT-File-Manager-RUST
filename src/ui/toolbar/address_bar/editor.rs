use super::{AddressBar, EditOrigin};
use crate::app::address_suggestions::AddressEdit;
use eframe::egui::{
    self,
    text::{CCursor, CCursorRange},
    util::undoer::{Settings, Undoer},
};
use parking_lot::Mutex;
use std::sync::Arc;

// Undoer shares each point with the active editor. Moving the caret updates
// where the next edit can be undone without adding a step or clearing redo.
#[derive(Default)]
struct EditPoint {
    edit: AddressEdit,
    cursor: Mutex<CCursorRange>,
}

impl PartialEq for EditPoint {
    fn eq(&self, other: &Self) -> bool {
        self.edit == other.edit
    }
}

#[derive(Clone, Default)]
pub(super) struct EditHistory {
    owner: Option<egui::Id>,
    directory: String,
    current: Arc<EditPoint>,
    points: Undoer<Arc<EditPoint>>,
}

impl EditHistory {
    fn update(&mut self, edit: AddressEdit, cursor: CCursorRange) {
        if self.current.edit == edit {
            *self.current.cursor.lock() = cursor;
        } else {
            self.current = Arc::new(EditPoint {
                edit,
                cursor: Mutex::new(cursor),
            });
        }
    }

    pub(super) fn feed(&mut self, ctx: &egui::Context) {
        self.points.feed_state(ctx.input(|i| i.time), &self.current);
    }
}

impl AddressBar<'_> {
    pub(super) fn prepare_editor(
        &mut self,
        ctx: &egui::Context,
        id: egui::Id,
        current: &str,
        select_all: bool,
    ) -> EditHistory {
        let mut history = ctx
            .data_mut(|data| data.remove_temp::<EditHistory>(id))
            .unwrap_or_default();
        // Different tabs and panes can show exactly the same text.
        let same_field =
            history.owner == Some(self.owner) && self.suggestions.tracks_input(self.input);
        let replaced = !same_field || history.directory != current;
        if !select_all && !replaced {
            return history;
        }
        // A folder change can leave the text selected in this same editor.
        // A paste should still replace that selection.
        let mut state = if same_field {
            egui::TextEdit::load_state(ctx, id).unwrap_or_default()
        } else {
            egui::text_edit::TextEditState::default()
        };
        if replaced {
            history.owner = Some(self.owner);
            current.clone_into(&mut history.directory);
            history.points = Undoer::default();
            *self.suggestions = Default::default();
            // Use egui's Undoer with AddressEdit in place of a second,
            // text-only history that cannot distinguish a Tab from typing.
            state.set_undoer(Undoer::with_settings(Settings {
                max_undos: 0,
                ..Default::default()
            }));
        }
        self.suggestions.reset_for_input(self.input, current);
        let end = CCursor::new(self.input.chars().count());
        let cursor = if select_all {
            CCursorRange::two(CCursor::new(0), end)
        } else {
            state.cursor.char_range().unwrap_or(CCursorRange::one(end))
        };
        history.update(self.suggestions.edit_snapshot(), cursor);
        state.cursor.set_char_range(Some(cursor));
        state.store(ctx, id);
        ctx.request_repaint();
        history
    }

    // Match TextEdit's automatic checkpoints on both sides of input processing.
    pub(super) fn record_edit(
        &self,
        ctx: &egui::Context,
        id: egui::Id,
        history: &mut EditHistory,
        changed: bool,
    ) {
        let range = egui::TextEdit::load_state(ctx, id)
            .and_then(|state| state.cursor.char_range())
            .unwrap_or_default();
        if changed {
            history.update(self.suggestions.edit_snapshot(), range);
        } else {
            *history.current.cursor.lock() = range;
        }
        history.feed(ctx);
    }

    pub(super) fn restore_edit(
        &mut self,
        ctx: &egui::Context,
        id: egui::Id,
        history: &mut EditHistory,
        redo: bool,
    ) -> Option<EditOrigin> {
        let mut state = egui::TextEdit::load_state(ctx, id)?;
        let point = if redo {
            history.points.redo(&history.current)
        } else {
            history.points.undo(&history.current)
        }?;
        history.current = point.clone();
        self.suggestions.restore_edit(
            ctx,
            self.input,
            &history.directory,
            self.source,
            &point.edit,
        );
        *self.show_history = false;
        state.cursor.set_char_range(Some(*point.cursor.lock()));
        state.store(ctx, id);
        ctx.request_repaint();
        Some(point.edit.origin)
    }

    pub(super) fn complete(
        &mut self,
        ctx: &egui::Context,
        id: egui::Id,
        history: &mut EditHistory,
    ) {
        let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        // The usual timed undo points would group a quick Tab with typing
        // on either side of it. Save both boundaries explicitly.
        history.points.add_undo(&history.current);
        self.suggestions.complete(self.input);
        let end = CCursorRange::one(CCursor::new(self.input.chars().count()));
        state.cursor.set_char_range(Some(end));
        history.update(self.suggestions.edit_snapshot(), end);
        history.feed(ctx);
        history.points.add_undo(&history.current);
        state.store(ctx, id);
        ctx.request_repaint();
    }
}
