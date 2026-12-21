//! The modal is rendered before file views; its command is dispatched after them.
mod categories;
mod chrome;
mod description;
mod highlight;
mod keyboard;
mod layout;
mod list;
mod row;
mod search_field;
mod selection;
mod shortcuts;
mod tooltip;
pub(crate) use keyboard::consume_toggle;
#[cfg(test)]
mod description_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod selection_tests;
#[cfg(test)]
mod tests;

use crate::app::command_palette::{
    availability::CommandContext, catalog::Command, CommandPaletteState,
};
use crate::app::{shortcuts::ShortcutBindings, ImageViewerApp};
use crate::ui::theme;
use eframe::egui;
#[cfg(test)]
use rust_i18n::t;

fn input_id() -> egui::Id {
    egui::Id::new("command_palette_query")
}

fn modal_id() -> egui::Id {
    egui::Id::new("command_palette_modal")
}

pub(crate) fn surrender_focus(ctx: &egui::Context) {
    let focused = ctx.memory(|memory| memory.focused());
    if let Some(response) = focused.and_then(|id| ctx.read_response(id)) {
        if response.layer_id.id == modal_id() {
            response.surrender_focus();
        }
    }
}

pub(crate) fn render(app: &mut ImageViewerApp, ctx: &egui::Context) -> Option<Command> {
    // An asynchronous notification can open a higher-priority dialog while we are open.
    if app.command_palette_blocked() {
        app.command_palette.close(ctx);
        return None;
    }
    let context = CommandContext::from_app(app);
    render_dialog(ctx, &mut app.command_palette, &context, &app.shortcuts)
}

fn render_dialog(
    ctx: &egui::Context,
    state: &mut CommandPaletteState,
    context: &CommandContext,
    shortcuts: &ShortcutBindings,
) -> Option<Command> {
    let mut execute = None;
    let close = consume_toggle(shortcuts, ctx);
    let keys = keyboard::read(ctx, &mut state.search_composing, state.query.is_empty());
    let colors = theme::settings_colors(ctx);
    let response = egui::Modal::new(modal_id())
        .area(egui::Modal::default_area(modal_id()).constrain_to(ctx.viewport_rect()))
        .frame(
            egui::Frame::window(&ctx.global_style())
                .fill(theme::effects::overlay(ctx, colors.sidebar))
                .stroke(egui::Stroke::new(1.0, colors.card_border))
                .inner_margin(egui::Margin::ZERO)
                .corner_radius(8.0),
        )
        .show(ctx, |ui| {
            let bounds = layout::Layout::allocate(ui);
            let opening = state.request_focus;
            let toggle = chrome::header(ui, bounds.header, state.details_hidden, &keys);
            if toggle.is_some() {
                state.details_hidden = !state.details_hidden;
                ctx.request_repaint();
            }
            let (input, cleared) = search_field::render(ui, bounds.search, state, &keys);
            if toggle
                .as_ref()
                .is_some_and(|response| response.clicked_by(egui::PointerButton::Primary))
            {
                input.request_focus();
            }
            let (filtered, filter_activated) =
                categories::render(ui, bounds.categories, state, &keys, &input, opening);
            if filtered || cleared {
                ctx.request_repaint();
            }
            let (results, details) = layout::panels(ui, bounds.body, state.details_hidden);
            let vertical = egui::Layout::top_down(egui::Align::Min);
            let mut list = layout::region(ui, results, "command_list", vertical);
            let previous = state.selected_command;
            let results_changed = input.changed() || filtered;
            let (selected, row_clicked) = list::render(
                &mut list,
                state,
                context,
                shortcuts,
                &keys,
                results_changed,
                opening,
            );
            if let Some(details) = details {
                let mut panel = layout::region(ui, details, "command_details", vertical);
                let described = selected.map(|selection| selection.command);
                description::render(
                    &mut panel,
                    selected,
                    shortcuts,
                    state.described != described,
                );
                state.described = described;
            }
            let runnable = selected.and_then(list::Selected::runnable);
            let run_clicked = chrome::footer(ui, bounds.footer, runnable);
            // Availability or remapping may remove the command the user was about to confirm.
            let selection_replaced = previous.is_some()
                && previous != state.selected_command
                && !results_changed
                && !keys.up
                && !keys.down;
            let run_pressed = keys.run
                && toggle.is_none()
                && !cleared
                && !filter_activated
                && !selection_replaced;
            if row_clicked || run_clicked || run_pressed {
                execute = runnable;
            }
        });
    let close = close || keys.close || response.should_close();
    if close || execute.is_some() {
        state.close(ctx);
        // Ignore a coincident Enter/click when Escape or the backdrop closes the palette.
        if close {
            execute = None;
        }
    }
    execute
}

/// Block raw keyboard handlers as well as widgets, including the closing frame.
pub(crate) fn block_background_input(ctx: &egui::Context) {
    ctx.input_mut(|input| {
        input.events.retain(|event| {
            !matches!(
                event,
                egui::Event::Key { .. }
                    | egui::Event::Text(_)
                    | egui::Event::Copy
                    | egui::Event::Cut
                    | egui::Event::Paste(_)
                    | egui::Event::MouseWheel { .. }
            )
        });
        input.smooth_scroll_delta = egui::Vec2::ZERO;
        input.raw.dropped_files.clear();
        input.raw.hovered_files.clear();
    });
}
