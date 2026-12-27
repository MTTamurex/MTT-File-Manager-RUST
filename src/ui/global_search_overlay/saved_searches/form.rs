use super::*;
use egui::{text::CCursor, text::CCursorRange, Button, RichText, TextEdit};

const NAME_LIMIT: usize = 80;

pub(super) fn suggestion(query: &str) -> String {
    let mut chars = query.trim().chars();
    let Some(first) = chars.next() else {
        // A regex consisting solely of spaces is a valid literal pattern.
        return t!("search.saved_regex").into_owned();
    };
    first.to_uppercase().chain(chars).take(NAME_LIMIT).collect()
}

pub(super) fn render(
    ui: &mut egui::Ui,
    search: &mut GlobalSearchState,
    tags: &Tags,
    height: f32,
) -> Option<Command> {
    let saveable = controls::can_save(search, tags);
    if search.saved.form_chips.is_empty() {
        search.saved.form_chips = summary::criteria(&SavedSearch::capture(search), tags);
    }
    egui::ScrollArea::vertical()
        .id_salt("saved_search_form")
        .max_height(height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let colors = theme::settings_colors(ui.ctx());
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.horizontal(|ui| {
                let (icon, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(20.0), egui::Sense::hover());
                controls::bookmark(ui, icon.center(), colors.accent, true);
                settings_ui::sub_header(ui, &t!("search.save_title"));
            });
            ui.add_space(14.0);
            ui.label(RichText::new(t!("search.saved_name")).color(colors.secondary));
            ui.add_space(5.0);
            let saved = &mut search.saved;
            let enter = editor(ui, saved);
            ui.add_space(12.0);
            egui::ScrollArea::vertical()
                .id_salt("criteria")
                .max_height(88.0)
                .auto_shrink([false, true])
                .show(ui, |ui| summary::chips(ui, &saved.form_chips));
            let error = match saved.status {
                Some(Status::Duplicate) => Some(t!("search.saved_duplicate")),
                Some(Status::Invalid) => Some(t!("search.saved_unavailable")),
                Some(Status::Failed) => Some(t!("search.saved_error")),
                _ => None,
            };
            if let Some(error) = error {
                ui.add_space(8.0);
                ui.colored_label(colors.warning, error);
            }
            ui.add_space(12.0);
            layout::divider(ui);
            ui.add_space(12.0);
            let enabled = saveable && !saved.name.trim().is_empty();
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 32.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    let save = ui.add_enabled(
                        enabled,
                        Button::new(
                            RichText::new(t!("tabs.save_group_save"))
                                .color(theme::accent_text_color(ui.ctx())),
                        )
                        .fill(colors.accent)
                        .corner_radius(6)
                        .min_size(egui::vec2(64.0, 32.0)),
                    );
                    let cancel = ui.add_enabled(
                        !saved.busy(),
                        Button::new(t!("tabs.save_group_cancel"))
                            .frame(false)
                            .min_size(egui::vec2(58.0, 32.0)),
                    );
                    if saved.busy() {
                        ui.spinner();
                    }
                    if cancel.clicked() {
                        Some(Command::Back)
                    } else if enabled && (enter || save.clicked()) {
                        Some(Command::Save)
                    } else {
                        None
                    }
                },
            )
            .inner
        })
        .inner
}

fn editor(ui: &mut egui::Ui, saved: &mut SavedSearches) -> bool {
    let busy = saved.busy();
    let focus = !busy && std::mem::take(&mut saved.focus);
    let id = ui.id().with("saved_search_name");
    let enter =
        !busy && crate::ui::dialog_input::submit_on_enter(ui, id, focus, &mut saved.composing);
    let colors = theme::settings_colors(ui.ctx());
    let focused = focus || ui.memory(|m| m.has_focus(id));
    let frame = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(8, 4))
        .corner_radius(layout::CONTROL_RADIUS as u8)
        .fill(theme::input_bg_color(ui.ctx()))
        .stroke((
            1.0,
            if focused {
                colors.accent
            } else {
                colors.card_border
            },
        ));
    let response = ui
        .add_enabled_ui(!busy, |ui| {
            ui.add_sized(
                [ui.available_width(), 34.0],
                TextEdit::singleline(&mut saved.name)
                    .id(id)
                    .frame(frame)
                    .text_color(colors.text)
                    .vertical_align(egui::Align::Center)
                    .char_limit(NAME_LIMIT)
                    .hint_text(t!("search.saved_name")),
            )
        })
        .inner;
    if focus {
        response.request_focus();
        let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(0),
            CCursor::new(saved.name.chars().count()),
        )));
        state.store(ui.ctx(), id);
    }
    if response.changed() {
        saved.status = None;
    }
    enter
}
