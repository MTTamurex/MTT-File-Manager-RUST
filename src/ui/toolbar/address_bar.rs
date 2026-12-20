use super::{address_popup::Rows, ToolbarAction};
use crate::app::address_suggestions::{AddressSuggestions, EditOrigin, SuggestionSource};
use crate::app::shortcuts::{ShortcutAction, ShortcutBindings};
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

mod editor;
mod keyboard;

pub struct AddressBar<'a> {
    pub owner: egui::Id,
    pub input: &'a mut String,
    pub editing: bool,
    pub show_history: &'a mut bool,
    pub focus_request: &'a mut bool,
    pub recent_paths: &'a [(String, String)],
    pub suggestions: &'a mut AddressSuggestions,
    pub source: SuggestionSource<'a>,
}

impl AddressBar<'_> {
    /// Transfer focus before the search field can process a simultaneous paste.
    pub(super) fn prepare_focus(
        &mut self,
        ui: &egui::Ui,
        id: egui::Id,
        shortcuts: &ShortcutBindings,
    ) {
        if ui.memory(|m| m.has_focus(id))
            && shortcuts.consume_pressed(ShortcutAction::FocusAddressBar, ui.ctx())
        {
            *self.focus_request = true;
            *self.show_history = false;
        }
        if *self.focus_request {
            ui.memory_mut(|m| m.request_focus(id));
        }
    }

    pub(super) fn render(
        &mut self,
        ui: &mut egui::Ui,
        bar: egui::Rect,
        current: &str,
        id: egui::Id,
    ) -> Option<ToolbarAction> {
        let activating = std::mem::take(self.focus_request);
        let was_choosing = !activating && self.suggestions.has_choice_for(self.input);
        let mut history = self.prepare_editor(ui.ctx(), id, current, activating);
        let popup_pressed =
            self.suggestions.popup_pressed || super::address_popup::pressed(ui.ctx());
        let previous_selection = self.suggestions.selection_before_refresh();
        let was_suggesting = self.suggestions.is_suggesting();
        let loaded = self
            .suggestions
            .poll(ui.ctx(), self.input, current, self.source);
        if loaded && self.suggestions.len() > 0 {
            *self.show_history = false;
        }
        let keys = self.take_completion_keys(ui, id, popup_pressed);
        history.feed(ui.ctx());
        let before = self.apply_keys(ui, id, &mut history, keys.before_edit);
        // Undo can start another read. A later caret move must also cancel
        // a Tab queued against that restored prefix in this same pass.
        if keys.cancel_pending {
            self.suggestions.pending_keys.clear();
        }
        // TextEdit releases focus on Enter. Only an editor that owned the
        // keyboard before that release can confirm the address.
        let had_focus = ui.memory(|memory| memory.has_focus(id));
        let (text_rect, close_rect) = edit_rects(
            bar,
            *self.show_history && !self.recent_paths.is_empty(),
            ui.spacing().item_spacing.x,
        );
        let response = ui.put(
            text_rect,
            egui::TextEdit::singleline(self.input)
                .hint_text(t!("toolbar.path_placeholder"))
                .id(id)
                .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(4, 2)))
                .text_color(theme::text_color(ui.ctx()))
                .vertical_align(egui::Align::Center),
        );
        let menu = crate::ui::components::inline_rename::add_text_context_menu(
            ui, &response, self.input, false,
        );
        // TextEdit reports a deletion even at the end of the buffer. Pasting
        // the same spelling over a selection is still an explicit replacement.
        let changed = menu.text_changed
            || (response.changed()
                && (keys.inserted_text || !self.suggestions.tracks_input(self.input)));
        if changed {
            if self
                .suggestions
                .edit(ui.ctx(), self.input, current, self.source)
            {
                *self.show_history = false;
            }
        } else if response.clicked()
            && !self.suggestions.is_suggesting()
            && !self.recent_paths.is_empty()
        {
            *self.show_history = true;
        }
        self.record_edit(ui.ctx(), id, &mut history, changed);
        let after = self.apply_keys(ui, id, &mut history, keys.after_edit);
        ui.data_mut(|data| data.insert_temp(id, history));
        let restored = after.or(before.filter(|_| !changed));
        let changed = changed || restored.is_some();
        if !keys.deferred.is_empty() {
            self.suggestions.deferred_input = keys.deferred;
            ui.ctx().request_repaint();
        }
        let moved = keys.moved || self.suggestions.selected != previous_selection;
        // The press belongs to the popup until release, even if typing or
        // Escape removes the last match in the meantime.
        let (down, released) = ui.input(|i| (i.pointer.any_down(), i.pointer.any_released()));
        self.suggestions.popup_pressed = popup_pressed && down;

        let close_clicked = close_rect.is_some_and(|rect| {
            render_centered_clear_button(
                ui,
                rect,
                "close_address_history",
                &t!("toolbar.close_history"),
            )
            .clicked()
        });
        if menu.menu_active {
            return None;
        }

        let owns_keys = had_focus || response.has_focus();
        if owns_keys {
            keyboard::consume_cursor_keys(ui);
        }
        let escape =
            owns_keys && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let enter =
            owns_keys && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        // A click only wins if its release preceded the key and the row
        // still represents the destination that was pressed.
        if (!enter && !escape) || keys.released_before_finish {
            if close_clicked {
                *self.show_history = false;
                response.request_focus();
                return None;
            }
            if let Some(action) = self.popup(ui.ctx(), bar, changed || activating, moved) {
                response.surrender_focus();
                return Some(action);
            }
            // A click on another control already ended this edit. Consume
            // the later key without overriding the action of that control.
            if !activating && !popup_pressed && response.clicked_elsewhere() {
                *self.show_history = false;
                return Some(ToolbarAction::CancelPathInput);
            }
        }
        if escape {
            if was_suggesting || self.suggestions.is_suggesting() {
                self.suggestions.dismiss();
                if !response.has_focus() {
                    response.request_focus();
                }
                return None;
            }
            response.surrender_focus();
            return Some(ToolbarAction::CancelPathInput);
        }
        if enter {
            if let Some(row) = self.suggestions.selected {
                return Some(self.open(row));
            }
            if let Some(completed) = self.suggestions.completed.take() {
                return Some(ToolbarAction::OpenAddressSuggestion {
                    path: completed.path,
                    is_dir: completed.is_dir,
                });
            }
            // A replacement at the same path can even have a different type.
            // Let the user see the new state before accepting another Enter.
            let lost_choice =
                (was_choosing && !changed) || restored == Some(EditOrigin::Completion);
            if lost_choice || self.suggestions.awaiting_target() {
                response.request_focus();
                return None;
            }
            return Some(ToolbarAction::CommitPathInput(self.input.clone()));
        }

        if popup_pressed && (down || released) {
            if !response.has_focus() {
                response.request_focus();
            }
            return None;
        }
        if !activating && response.lost_focus() {
            *self.show_history = false;
            return Some(ToolbarAction::CancelPathInput);
        }
        None
    }

    fn popup(
        &mut self,
        ctx: &egui::Context,
        bar: egui::Rect,
        mut reset_scroll: bool,
        moved: bool,
    ) -> Option<ToolbarAction> {
        let rows = if self.suggestions.len() > 0 {
            // The first results for a new prefix can arrive several frames
            // later. Metadata refreshes should leave the scroll position alone.
            reset_scroll |= std::mem::take(&mut self.suggestions.reset_scroll);
            Rows::Suggestions(self.suggestions)
        } else if *self.show_history && !self.recent_paths.is_empty() {
            Rows::History(self.recent_paths)
        } else {
            return None;
        };
        let index = rows.show(ctx, bar, reset_scroll, moved)?;
        *self.show_history = false;
        Some(match rows {
            Rows::Suggestions(_) => self.open(index),
            Rows::History(paths) => ToolbarAction::SelectAddressHistoryPath(paths[index].1.clone()),
        })
    }

    fn open(&self, row: usize) -> ToolbarAction {
        ToolbarAction::OpenAddressSuggestion {
            path: self.suggestions.path(row),
            is_dir: self.suggestions.get(row).is_dir,
        }
    }
}

pub(super) fn edit_rects(
    bar: egui::Rect,
    show_close: bool,
    spacing: f32,
) -> (egui::Rect, Option<egui::Rect>) {
    let mut text = bar.shrink2(egui::vec2(4.0, 1.0));
    let close = show_close.then(|| {
        let rect = egui::Rect::from_min_max(
            egui::pos2((text.right() - 22.0).max(text.left()), text.top()),
            text.max,
        );
        text.max.x = (rect.left() - spacing).max(text.left());
        rect
    });
    (text, close)
}

pub(super) fn render_centered_clear_button(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id_salt: &str,
    tooltip: &str,
) -> egui::Response {
    let response = ui.interact(rect, ui.id().with(id_salt), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tooltip)
    });
    if response.hovered() {
        ui.painter().rect_filled(
            rect,
            3.0,
            if ui.visuals().dark_mode {
                theme::color_dark_hover()
            } else {
                theme::color_hover()
            },
        );
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            3.0,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Inside,
        );
    }

    let center = rect.center();
    let half = 4.0;
    let stroke = egui::Stroke::new(1.5, theme::secondary_text_color(ui.ctx()));
    ui.painter().line_segment(
        [
            center + egui::vec2(-half, -half),
            center + egui::vec2(half, half),
        ],
        stroke,
    );
    ui.painter().line_segment(
        [
            center + egui::vec2(half, -half),
            center + egui::vec2(-half, half),
        ],
        stroke,
    );
    response.on_hover_text(tooltip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_and_close_button_fit_inside_bar_and_share_its_center() {
        for width in [100.0, 240.0, 800.0] {
            let bar = egui::Rect::from_min_size(egui::pos2(15.0, 30.0), egui::vec2(width, 26.0));
            let (text, close) = edit_rects(bar, true, 8.0);
            let close = close.unwrap();
            assert!(bar.contains_rect(text));
            assert!(bar.contains_rect(close));
            assert_eq!(text.center().y, bar.center().y);
            assert_eq!(close.center().y, bar.center().y);
            assert_eq!(close.left() - text.right(), 8.0);
            assert_eq!(close.width(), 22.0);
            let (full_text, close) = edit_rects(bar, false, 8.0);
            assert!(close.is_none());
            assert!(full_text.width() > text.width());
        }
    }
}
