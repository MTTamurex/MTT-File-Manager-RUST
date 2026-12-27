//! Saved searches share one catalog between the header, the start state and
//! the two anchored popups. Only choosing a row schedules a query.
mod controls;
mod form;
mod list;
mod menu;
mod summary;

use super::{engine_picker, filter_panel, filters, layout, query_dispatch, results_toolbar};
use crate::app::global_search_state::{
    saved::{Action, Entry, SavedPopup, SavedSearch, SavedSearches, Status},
    GlobalSearchInteractionTarget, GlobalSearchState, RegexSearchError,
};
use crate::app::ImageViewerApp;
use crate::ui::components::settings_ui::{self, SettingsIcon, ToolButton};
use crate::ui::{held_keys, theme};
use eframe::egui;
use rust_i18n::t;

pub(super) use controls::save_width;
type Tags = rustc_hash::FxHashMap<i64, crate::domain::file_tag::FileTag>;

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Back,
    ViewAll,
    Save,
    Run(usize),
    AskRemove(usize),
    Remove(i64),
}

fn anchor_id(popup: SavedPopup) -> egui::Id {
    egui::Id::new(match popup {
        SavedPopup::Menu => "global_search_saved_menu",
        SavedPopup::Save => "global_search_save_button",
    })
}

fn open(ctx: &egui::Context, app: &mut ImageViewerApp, popup: SavedPopup) {
    filter_panel::close_popups(ctx);
    egui::Popup::close_all(ctx);
    app.context_menu.close();
    let search = &mut app.global_search;
    let saved = &mut search.saved;
    if popup == SavedPopup::Save {
        saved.name = form::suggestion(&search.query);
        saved.status = None;
    } else if saved.status == Some(Status::Failed) {
        saved.submit(Action::Load, &app.app_state_db, ctx);
    }
    saved.popup = Some(popup);
    saved.cursor = 0;
    saved.focus = true;
    saved.confirm_remove = None;
    search.focus_request = false;
    held_keys::reserve_activation_keys(ctx);
    ctx.request_repaint();
}

fn dismiss(ctx: &egui::Context, search: &mut GlobalSearchState) {
    if let Some(popup) = search.saved.popup {
        crate::ui::dialog_input::surrender_focus(ctx, anchor_id(popup).with("popup"));
    }
    search.saved.dismiss();
    search.focus_request = true;
    search.interaction_target = GlobalSearchInteractionTarget::SearchInput;
    held_keys::reserve_on_dismissal(ctx);
    ctx.request_repaint();
}

pub(super) fn back(ctx: &egui::Context, search: &mut GlobalSearchState) {
    if search.saved.confirm_remove.take().is_some() {
        search.saved.focus = true;
        held_keys::reserve_on_dismissal(ctx);
        ctx.request_repaint();
    } else {
        dismiss(ctx, search);
    }
}

/// Poll even after closing Global Search: a confirmed write can still finish.
pub(super) fn receive(ctx: &egui::Context, app: &mut ImageViewerApp) {
    let search = &mut app.global_search;
    let Some(status) = search.saved.receive() else {
        return;
    };
    if status == Status::Saved {
        let name = std::mem::take(&mut search.saved.name);
        if search.saved.popup == Some(SavedPopup::Save) {
            dismiss(ctx, search);
        }
        if app.app_state_db.is_on_primary_path() {
            app.notifications
                .success(t!("search.saved_ok", name = name.trim()));
        } else {
            app.notifications.warning(t!("search.saved_temporary"));
        }
    } else if search.saved.popup != Some(SavedPopup::Save) {
        match status {
            Status::Failed if search.saved.popup.is_none() => {
                app.notifications.error(t!("search.saved_error"))
            }
            Status::Invalid => app.notifications.warning(t!("search.saved_unavailable")),
            Status::Duplicate => app.notifications.warning(t!("search.saved_duplicate")),
            _ => {}
        }
    }
    ctx.request_repaint();
}

pub(super) fn button(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    if controls::header(ui, &app.global_search).clicked() {
        open(ui.ctx(), app, SavedPopup::Menu);
    }
}

pub(super) fn save_button(ui: &mut egui::Ui, app: &mut ImageViewerApp, rect: egui::Rect) {
    if controls::save(ui, &app.global_search, &app.tag_definitions, rect).clicked() {
        open(ui.ctx(), app, SavedPopup::Save);
    }
}

pub(super) fn quick_access(ui: &mut egui::Ui, app: &mut ImageViewerApp, rect: egui::Rect) {
    if let Some(command) = list::quick_access(ui, &app.global_search, &app.tag_definitions, rect) {
        handle(ui.ctx(), app, command);
    }
}

pub(super) fn render_popup(ctx: &egui::Context, app: &mut ImageViewerApp) {
    if let Some(command) = popup(ctx, &mut app.global_search, &app.tag_definitions) {
        handle(ctx, app, command);
    }
}

fn popup(ctx: &egui::Context, search: &mut GlobalSearchState, tags: &Tags) -> Option<Command> {
    let kind = search.saved.popup?;
    let anchor = ctx.read_response(anchor_id(kind))?;
    let (align, width, padding) = match kind {
        SavedPopup::Save => (egui::RectAlign::BOTTOM_END, 300.0_f32, 14),
        SavedPopup::Menu => (egui::RectAlign::BOTTOM_START, 372.0_f32, 8),
    };
    let colors = theme::settings_colors(ctx);
    let frame = egui::Frame::popup(&ctx.global_style())
        .inner_margin(padding)
        .corner_radius(9)
        .fill(colors.card)
        .stroke((1.0, colors.card_border));
    let screen = ctx.content_rect();
    let width = width.min(screen.width() - 16.0).max(1.0);
    let height =
        (screen.bottom() - anchor.rect.bottom() - 20.0 - frame.total_margin().sum().y).max(100.0);
    let mut visible = true;
    let response = egui::Popup::from_response(&anchor)
        .id(anchor.id.with("popup"))
        .align(align)
        .align_alternatives(&[])
        .gap(6.0)
        .width(width)
        .frame(frame)
        .open_bool(&mut visible)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width((width - frame.total_margin().sum().x).max(1.0));
            // A popup remembers its last size. Let the scroll area grow when
            // loading finishes, a warning appears or the window gets taller.
            ui.set_max_height(height);
            settings_ui::use_card_control_colors(ui, &colors);
            match kind {
                SavedPopup::Save => form::render(ui, search, tags, height),
                SavedPopup::Menu => menu::render(ui, &mut search.saved, tags, height),
            }
        })?;
    if visible {
        response.inner
    } else {
        Some(Command::Back)
    }
}

fn handle(ctx: &egui::Context, app: &mut ImageViewerApp, command: Command) {
    let search = &mut app.global_search;
    match command {
        Command::Back => back(ctx, search),
        Command::ViewAll => open(ctx, app, SavedPopup::Menu),
        Command::Save => {
            let action = Action::Save(
                search.saved.name.trim().to_owned(),
                SavedSearch::capture(search),
            );
            search.saved.submit(action, &app.app_state_db, ctx);
            held_keys::reserve_activation_keys(ctx);
        }
        Command::AskRemove(index) => {
            search.saved.confirm_remove = Some(search.saved.entries[index].id);
            search.saved.cursor = index;
            search.saved.focus = true;
            held_keys::reserve_activation_keys(ctx);
        }
        Command::Remove(id) => {
            search
                .saved
                .submit(Action::Remove(id), &app.app_state_db, ctx);
            held_keys::reserve_activation_keys(ctx);
        }
        Command::Run(index) => {
            let Some(saved) = search.saved.entries[index].search.clone() else {
                return;
            };
            let changed = saved.engine != search.engine;
            dismiss(ctx, search);
            run(search, &saved);
            // Keep the original scope even if an indexed drive is now offline.
            let mask = app.drive_state.last_drive_bitmask;
            if let Some(drive) = saved.filters.drive_filter.filter(|drive| {
                mask != 0
                    && mtt_search_protocol::drive_bit(*drive).is_some_and(|bit| mask & bit == 0)
            }) {
                app.notifications.warning(t!(
                    "search.saved_drive_missing",
                    drive = format!("{drive}:")
                ));
            }
            if changed {
                app.save_global_search_engine_preference();
            }
        }
    }
    ctx.request_repaint();
}

fn run(search: &mut GlobalSearchState, saved: &SavedSearch) {
    search.everything_view.stop();
    search.clear_transient_results();
    search.result_source = None;
    search.everything_tags = None;
    search.shell_refresh_request_id = None;
    saved.restore(search);
    // The next normal dispatch expands the current tag tree and obtains fresh pages.
    query_dispatch::query_edited(search);
}

#[cfg(test)]
mod tests;
