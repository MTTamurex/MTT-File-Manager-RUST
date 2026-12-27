//! Search lives only while the settings window is open. Results replace the
//! current page, so typing or choosing a match cannot activate its controls.
use super::{content_scroll, keyboard, SettingsSection};
use crate::app::shortcuts::{ShortcutBindings, ShortcutEditorState};
use crate::ui::components::settings_ui::{self, reveal, SettingsIcon};
use crate::ui::{dialog_input, held_keys, theme};
use eframe::egui::{self, Key, Modifiers};
use index::{Destination, Results};
use rust_i18n::t;

mod catalog;
mod index;
mod list;
#[cfg(test)]
mod tests;

#[derive(Clone)]
struct Highlight {
    destination: Destination,
    until: f64,
    jump_passes: u8,
}

#[derive(Clone, Default)]
pub(super) struct Search {
    query: String,
    composing: bool,
    results: Results,
    selected: usize,
    highlight: Option<Highlight>,
}

fn id(ctx: &egui::Context) -> egui::Id {
    egui::Id::new(("settings_search", ctx.viewport_id()))
}

pub(super) fn close(ctx: &egui::Context) {
    let id = id(ctx);
    ctx.data_mut(|data| data.remove::<Search>(id));
    egui::text_edit::TextEditState::default().store(ctx, id);
}

impl Search {
    pub fn load(ctx: &egui::Context, editor: &ShortcutEditorState) -> Self {
        let id = id(ctx);
        let mut search = ctx
            .data_mut(|data| data.remove_temp::<Self>(id))
            .unwrap_or_default();
        if editor.is_capturing() || keyboard::child_owns_input(ctx) {
            return search;
        }

        // Escape normally dismisses settings before the text field is drawn.
        if (!search.query.is_empty() || search.composing)
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            if !search.composing {
                search.clear(ctx);
            }
            ctx.memory_mut(|m| m.request_focus(id));
            held_keys::reserve_until_release(ctx, Key::Escape);
        }
        let mut find = false;
        held_keys::consume_key_presses(ctx, |key, modifiers, repeat| {
            let matches = key == Key::F && modifiers.ctrl && !modifiers.shift && !modifiers.alt;
            find |= matches && !repeat;
            matches
        });
        if find {
            use egui::text::{CCursor, CCursorRange};
            let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::two(
                CCursor::new(0),
                CCursor::new(search.query.chars().count()),
            )));
            state.store(ctx, id);
            ctx.memory_mut(|m| m.request_focus(id));
        }
        search
    }

    pub fn store(self, ctx: &egui::Context) {
        let id = id(ctx);
        ctx.data_mut(|data| data.insert_temp(id, self));
    }

    pub fn clear(&mut self, ctx: &egui::Context) {
        self.query.clear();
        self.results.clear();
        self.selected = 0;
        self.highlight = None;
        self.composing = false;
        egui::text_edit::TextEditState::default().store(ctx, id(ctx));
        ctx.request_repaint();
    }

    fn field(&mut self, ui: &mut egui::Ui) -> egui::Response {
        let hint = t!("settings.search_hint");
        let field = ui
            .horizontal(|ui| {
                let clear = !self.query.is_empty();
                let width = ui.available_width()
                    - if clear {
                        28.0 + ui.spacing().item_spacing.x
                    } else {
                        0.0
                    };
                let edit = egui::TextEdit::singleline(&mut self.query)
                    .id(id(ui.ctx()))
                    .desired_width(width)
                    .margin(egui::Margin {
                        left: 32,
                        right: 8,
                        top: 6,
                        bottom: 6,
                    })
                    .hint_text(format!("{hint}  (Ctrl+F)"));
                let field = settings_ui::text_field(ui, width, edit);
                ui.ctx()
                    .accesskit_node_builder(field.id, |node| node.set_label(hint.as_ref()));
                settings_ui::paint_icon(
                    ui.painter(),
                    SettingsIcon::Search,
                    field.rect.left_center() + egui::vec2(16.0, 0.0),
                    16.0,
                    theme::settings_colors(ui.ctx()).secondary,
                );
                if clear
                    && settings_ui::icon_button(ui, SettingsIcon::Close, &t!("search.clear_query"))
                        .clicked()
                {
                    self.clear(ui.ctx());
                    field.request_focus();
                }
                field
            })
            .inner;
        if field.gained_focus() {
            field.scroll_to_me(None);
        }
        ui.add_space(16.0);
        field
    }

    fn input(&mut self, ui: &egui::Ui) -> (isize, bool) {
        let id = id(ui.ctx());
        if !ui.memory(|m| m.has_focus(id)) || keyboard::child_owns_input(ui.ctx()) {
            self.composing = false;
            return (0, false);
        }
        let (step, submit, arrows) = ui.input_mut(|input| {
            let composing =
                dialog_input::composition_uses_input(&input.events, &mut self.composing);
            let submit = dialog_input::consume_enter(input);
            if !composing && self.query.trim().is_empty() {
                return (0, submit, false);
            }
            let down = input.count_and_consume_key(Modifiers::NONE, Key::ArrowDown);
            let up = input.count_and_consume_key(Modifiers::NONE, Key::ArrowUp);
            let step = if composing {
                0
            } else {
                down as isize - up as isize
            };
            (step, submit && !composing, down + up > 0)
        });
        if arrows {
            // egui already queued spatial navigation, including for IME candidates.
            ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        }
        (step, submit)
    }

    /// Returns true while the results pane owns the page area.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        section: &mut SettingsSection,
        shortcuts: &ShortcutBindings,
        editor: &mut ShortcutEditorState,
        editing_rule: bool,
    ) -> bool {
        let (step, submit) = self.input(ui);
        let field = self.field(ui);
        if field.has_focus() && editor.is_capturing() {
            editor.clear();
        }
        if self.query.trim().is_empty() {
            self.results.clear();
            return false;
        }
        self.highlight = None;
        let changed =
            self.results
                .update(&self.query, &rust_i18n::locale(), shortcuts, editing_rule);
        if changed {
            self.selected = 0;
        }
        let count = self.results.iter().len();
        self.selected = self
            .selected
            .saturating_add_signed(step)
            .min(count.saturating_sub(1));
        let clicked = list::show(ui, &self.results, self.selected, changed || step != 0);
        let chosen = clicked.or_else(|| {
            self.results
                .iter()
                .nth(self.selected)
                .filter(|_| submit && field.has_focus())
                .map(|entry| entry.destination)
        });
        if let Some(destination) = chosen {
            if ui.input(|i| i.is_scrolling()) {
                super::background::request_scroll_cancel(ui.ctx());
            }
            self.clear(ui.ctx());
            *section = destination.section;
            self.highlight = Some(Highlight {
                destination,
                until: ui.input(|i| i.time) + 2.0,
                // Pages with a scrollbar can wrap differently after the first layout.
                jump_passes: if destination.section == SettingsSection::Tags {
                    1
                } else {
                    2
                },
            });
            ui.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
                m.move_focus(egui::FocusDirection::None);
            });
            held_keys::reserve_activation_keys(ui.ctx());
        }
        true
    }

    pub fn page(
        &mut self,
        ui: &mut egui::Ui,
        section: SettingsSection,
        render: impl FnOnce(&mut egui::Ui),
    ) {
        let now = ui.input(|i| i.time);
        if self
            .highlight
            .as_ref()
            .is_some_and(|h| h.destination.section != section || now >= h.until)
        {
            self.highlight = None;
        }
        let target = self.highlight.as_mut().map(|highlight| {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(highlight.until - now));
            let jump = highlight.jump_passes > 0;
            if jump {
                highlight.jump_passes -= 1;
                if highlight.jump_passes > 0 {
                    ui.ctx()
                        .request_discard("measure settings page with its scrollbar");
                    ui.ctx().request_repaint();
                }
            }
            reveal::Target::new(
                highlight.destination.key,
                highlight.destination.parent,
                jump,
            )
        });
        reveal::scope(ui, target, |ui| {
            // Tags keeps its toolbar outside the list/detail scroll areas.
            if section == SettingsSection::Tags {
                render(ui);
                if let Some(rect) = reveal::highlight(ui) {
                    ui.scroll_to_rect(rect, None);
                }
            } else {
                content_scroll::show(ui, render);
            }
        });
    }
}
