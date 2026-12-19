use super::{address_popup::Rows, ToolbarAction};
use crate::app::address_suggestions::{AddressSuggestions, SuggestionSource};
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

mod keyboard;

pub struct AddressBar<'a> {
    pub input: &'a mut String,
    pub editing: bool,
    pub show_history: &'a mut bool,
    pub focus_request: &'a mut bool,
    pub recent_paths: &'a [(String, String)],
    pub suggestions: &'a mut AddressSuggestions,
    pub source: SuggestionSource<'a>,
}

impl AddressBar<'_> {
    pub(super) fn render(
        &mut self,
        ui: &mut egui::Ui,
        bar: egui::Rect,
        current: &str,
    ) -> Option<ToolbarAction> {
        let id = ui.make_persistent_id("address_edit");
        let activating = std::mem::take(self.focus_request);
        if activating {
            *self.suggestions = Default::default();
        }
        let loaded = self
            .suggestions
            .poll(ui.ctx(), self.input, current, self.source);
        if loaded && self.suggestions.len() > 0 {
            *self.show_history = false;
        }
        let keys = self.take_completion_keys(ui, id);
        self.apply_keys(ui, id, keys.before_edit);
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
        let changed = response.changed() || menu.text_changed;
        if changed {
            if self
                .suggestions
                .edit(ui.ctx(), self.input, current, self.source)
            {
                *self.show_history = false;
            }
        } else if response.clicked() && self.suggestions.len() == 0 && !self.recent_paths.is_empty()
        {
            *self.show_history = true;
        }
        self.apply_keys(ui, id, keys.after_edit);
        if !keys.deferred.is_empty() {
            self.suggestions.deferred_input = keys.deferred;
            ui.ctx().request_repaint();
        }
        let moved = (keys.moved || loaded) && self.suggestions.selected.is_some();

        if activating {
            response.request_focus();
            set_cursor(ui.ctx(), id, self.input, true);
        }
        if let Some(rect) = close_rect {
            if render_centered_clear_button(
                ui,
                rect,
                "close_address_history",
                &t!("toolbar.close_history"),
            )
            .clicked()
            {
                *self.show_history = false;
                response.request_focus();
                return None;
            }
        }
        if menu.menu_active {
            return None;
        }

        if response.has_focus() || response.lost_focus() {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                if self.suggestions.len() > 0 {
                    *self.suggestions = Default::default();
                    response.request_focus();
                    return None;
                }
                return Some(ToolbarAction::CancelPathInput);
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
                if let Some(row) = self.suggestions.selected {
                    return Some(self.open(row));
                }
                if let Some(path) = self.suggestions.completed_file.take() {
                    return Some(ToolbarAction::OpenAddressSuggestion {
                        path,
                        is_dir: false,
                    });
                }
                return Some(ToolbarAction::CommitPathInput(self.input.clone()));
            }
        }

        let rows = if self.suggestions.len() > 0 {
            Some(Rows::Suggestions(self.suggestions))
        } else if *self.show_history && !self.recent_paths.is_empty() {
            Some(Rows::History(self.recent_paths))
        } else {
            None
        };
        if let Some(rows) = rows {
            let (popup, clicked) = rows.show(ui.ctx(), bar, changed || loaded || activating, moved);
            if let Some(index) = clicked {
                *self.show_history = false;
                return Some(match rows {
                    Rows::Suggestions(_) => self.open(index),
                    Rows::History(paths) => {
                        ToolbarAction::SelectAddressHistoryPath(paths[index].1.clone())
                    }
                });
            }
            if ui.input(|i| {
                i.pointer.press_origin().is_some_and(|p| popup.contains(p))
                    || (i.pointer.any_released()
                        && i.pointer.interact_pos().is_some_and(|p| popup.contains(p)))
            }) {
                if !response.has_focus() {
                    response.request_focus();
                }
                return None;
            }
        }
        if !activating && (response.clicked_elsewhere() || response.lost_focus()) {
            *self.show_history = false;
            return Some(ToolbarAction::CancelPathInput);
        }
        None
    }

    fn open(&self, row: usize) -> ToolbarAction {
        ToolbarAction::OpenAddressSuggestion {
            path: self.suggestions.path(row),
            is_dir: self.suggestions.get(row).is_dir,
        }
    }
}

fn set_cursor(ctx: &egui::Context, id: egui::Id, text: &str, select_all: bool) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let end = egui::text::CCursor::new(text.chars().count());
    state.cursor.set_char_range(Some(if select_all {
        egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)
    } else {
        egui::text::CCursorRange::one(end)
    }));
    state.store(ctx, id);
    ctx.request_repaint();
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
