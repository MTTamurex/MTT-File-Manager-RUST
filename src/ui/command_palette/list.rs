use super::{keyboard::Keys, layout, row, selection};
use crate::app::command_palette::{
    availability::{disabled_reason, CommandContext},
    catalog::Command,
    search, CommandPaletteState,
};
use crate::app::shortcuts::ShortcutBindings;
use crate::ui::{
    components::settings_ui::{self, SettingsIcon},
    theme,
};
use eframe::egui;
use rust_i18n::t;

#[derive(Clone, Copy)]
pub(super) struct Selected {
    pub command: Command,
    pub reason: Option<&'static str>,
}

impl Selected {
    pub fn runnable(self) -> Option<Command> {
        self.reason.is_none().then_some(self.command)
    }
}

pub(super) fn render(
    ui: &mut egui::Ui,
    state: &mut CommandPaletteState,
    context: &CommandContext,
    shortcuts: &ShortcutBindings,
    keys: &Keys,
    results_changed: bool,
    opening: bool,
) -> (Option<Selected>, bool) {
    let pointer_selects = selection::pointer_moved(state, ui.ctx())
        && !opening
        && !keys.up
        && !keys.down
        && !keys.run
        && !results_changed;
    let refreshed = state.results.update(&state.query, shortcuts);
    let mut has_matches = false;
    let visible: Vec<_> = state
        .results
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            state
                .category
                .is_none_or(|category| entry.command.category_key() == category)
        })
        .filter_map(|(index, entry)| {
            has_matches = true;
            let reason = disabled_reason(entry.command, context);
            (!state.available_only || reason.is_none()).then_some((index, reason))
        })
        .collect();

    if results_changed {
        state.selected = 0;
        state.reveal_selected = true;
    } else if let Some(command) = state
        .selected_command
        .filter(|_| state.available_only || refreshed)
    {
        let index = visible
            .iter()
            .position(|&(index, _)| state.results.entries[index].command == command);
        state.reveal_selected |= index != Some(state.selected);
        if let Some(index) = index {
            state.selected = index;
        }
    }
    state.selected = state.selected.min(visible.len().saturating_sub(1));
    if keys.up {
        state.move_selection(visible.len(), true);
    }
    if keys.down {
        state.move_selection(visible.len(), false);
    }
    let normalized = search::normalize(state.query.trim());
    let grouped = normalized.is_empty();
    let colors = theme::settings_colors(ui.ctx());
    let mut scroll = layout::scroll(ui, "results");
    if opening || results_changed {
        scroll = scroll.vertical_scroll_offset(0.0);
    }
    let mut hovered = None;
    let mut focused = None;
    let mut focused_now = None;
    let mut clicked = None;
    scroll.show(ui, |ui| {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if visible.is_empty() {
                    empty(ui, has_matches);
                    return;
                }
                if !grouped {
                    heading(ui, &t!("command_palette.commands"), &colors);
                }
                let mut group = None;
                for (index, &(entry_index, reason)) in visible.iter().enumerate() {
                    let entry = &state.results.entries[entry_index];
                    let category = entry.command.category_key();
                    if grouped && group != Some(category) {
                        if group.is_some() {
                            ui.add_space(5.0);
                        }
                        heading(ui, &t!(category), &colors);
                        group = Some(category);
                    }
                    let selected = index == state.selected;
                    let response = row::render(ui, entry, shortcuts, &normalized, selected, reason);
                    if pointer_selects && response.contains_pointer() {
                        hovered = Some(index);
                    }
                    if response.has_focus() {
                        focused = Some(index);
                    }
                    if response.gained_focus() {
                        focused_now = Some(index);
                    }
                    if focused_now == Some(index) || (selected && state.reveal_selected) {
                        response.scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
                    }
                    if selection::activated(&response) && reason.is_none() {
                        clicked = Some(index);
                    }
                }
            });
    });
    state.reveal_selected = false;
    if let Some(index) = clicked {
        state.selected = index;
    } else if let Some(index) = focused_now.or(hovered) {
        if focused.is_some_and(|focused| focused != index) {
            ui.memory_mut(|memory| memory.request_focus(super::input_id()));
        }
        selection::select_row(state, index, ui.ctx());
    }
    let selected = visible
        .get(state.selected)
        .map(|&(index, reason)| Selected {
            command: state.results.entries[index].command,
            reason,
        });
    state.selected_command = selected.map(|entry| entry.command);
    (selected, clicked.is_some())
}

fn heading(ui: &mut egui::Ui, title: &str, colors: &theme::SettingsColors) {
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.add(
            egui::Label::new(egui::RichText::new(title).strong().color(colors.secondary))
                .truncate(),
        );
    });
}

fn empty(ui: &mut egui::Ui, has_matches: bool) {
    let colors = theme::settings_colors(ui.ctx());
    let (title, hint) = if has_matches {
        (
            t!("command_palette.no_available"),
            t!("command_palette.no_available_hint"),
        )
    } else {
        (
            t!("command_palette.no_matches"),
            t!("command_palette.no_matches_hint"),
        )
    };
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(24.0), egui::Sense::hover());
        settings_ui::paint_icon(
            ui.painter(),
            SettingsIcon::Search,
            rect.center(),
            18.0,
            colors.secondary,
        );
        ui.vertical(|ui| {
            ui.strong(title);
            ui.add(egui::Label::new(egui::RichText::new(hint).color(colors.secondary)).wrap());
        });
    });
}
