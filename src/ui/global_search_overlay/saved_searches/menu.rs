use super::*;
use egui::{vec2, Align, Key, Layout, Modifiers, RichText};

pub(super) fn render(
    ui: &mut egui::Ui,
    saved: &mut SavedSearches,
    tags: &Tags,
    height: f32,
) -> Option<Command> {
    let colors = theme::settings_colors(ui.ctx());
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        ui.add_space(6.0);
        settings_ui::sub_header(ui, &t!("search.saved"));
        if saved.busy() {
            ui.add(egui::Spinner::new().size(14.0));
        }
        controls::count(
            ui,
            saved.entries.len(),
            ui.max_rect().right_center() - vec2(6.0, 0.0),
        );
    });
    ui.add_space(4.0);
    layout::divider(ui);
    ui.add_space(4.0);
    if let Some(id) = saved.confirm_remove {
        let entry = saved
            .entries
            .get(saved.cursor)
            .filter(|entry| entry.id == id)?;
        return confirm_removal(ui, entry, std::mem::take(&mut saved.focus));
    }
    if saved.status == Some(Status::Failed) {
        ui.colored_label(colors.error, t!("search.saved_error"));
    }
    let len = saved.entries.len();
    if len == 0 {
        if !saved.busy() && saved.status != Some(Status::Failed) {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.colored_label(colors.secondary, t!("search.saved_empty"));
            });
            ui.add_space(6.0);
        }
        return None;
    }
    let row = list::row_height(ui, true);
    let max_height = (height - 40.0).clamp(row, 7.0 * row);
    let mut focus = !saved.busy() && std::mem::take(&mut saved.focus);
    saved.cursor = saved.cursor.min(len - 1);
    if !saved.busy() {
        focus |= navigate(
            ui,
            &mut saved.cursor,
            len,
            (max_height / row).floor() as usize,
        );
    }
    const LIST_ID: &str = "saved_search_list";
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt(LIST_ID)
        .max_height(max_height)
        .auto_shrink([false, true]);
    if focus {
        // Move the viewport before virtualizing so an off-screen keyboard
        // target can claim focus on the same frame.
        let id = ui.make_persistent_id(egui::IdSalt::new(LIST_ID));
        let offset = egui::scroll_area::State::load(ui.ctx(), id)
            .unwrap_or_default()
            .offset
            .y;
        let top = row * saved.cursor as f32;
        scroll =
            scroll.vertical_scroll_offset(offset.clamp((top + row - max_height).max(0.0), top));
    }
    let mut command = None;
    scroll.show_rows(ui, row, len, |ui, visible| {
        for index in visible {
            let (action, focused) =
                list::row(ui, saved, tags, index, true, focus && index == saved.cursor);
            if focused && !focus {
                saved.cursor = index;
            }
            if action.is_some() {
                command = action;
            }
        }
    });
    command
}

fn navigate(ui: &egui::Ui, cursor: &mut usize, len: usize, page: usize) -> bool {
    let next = ui.input_mut(|input| {
        let mut pressed = |key| input.consume_key(Modifiers::NONE, key);
        if pressed(Key::ArrowDown) {
            Some((*cursor + 1).min(len - 1))
        } else if pressed(Key::ArrowUp) {
            Some(cursor.saturating_sub(1))
        } else if pressed(Key::Home) {
            Some(0)
        } else if pressed(Key::End) {
            Some(len - 1)
        } else if pressed(Key::PageDown) {
            Some((*cursor + page).min(len - 1))
        } else if pressed(Key::PageUp) {
            Some(cursor.saturating_sub(page))
        } else {
            None
        }
    });
    if let Some(next) = next {
        ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        *cursor = next;
        true
    } else {
        false
    }
}

fn confirm_removal(ui: &mut egui::Ui, entry: &Entry, focus: bool) -> Option<Command> {
    let colors = theme::settings_colors(ui.ctx());
    egui::Frame::NONE
        .inner_margin(6)
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(t!("search.remove_confirm", name = entry.name.as_str())).wrap(),
            );
            ui.add_space(12.0);
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 30.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    let remove =
                        ui.button(RichText::new(t!("search.remove_saved")).color(colors.error));
                    let cancel = ui.button(t!("tabs.save_group_cancel"));
                    if focus {
                        cancel.request_focus();
                    }
                    if cancel.clicked() {
                        Some(Command::Back)
                    } else {
                        remove.clicked().then_some(Command::Remove(entry.id))
                    }
                },
            )
            .inner
        })
        .inner
}
