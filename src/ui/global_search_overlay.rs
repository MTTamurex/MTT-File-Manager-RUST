//! Global search overlay modal (Spotlight-style).
//! Activated via Ctrl+Shift+F or the secondary toolbar button.

use crate::app::global_search_state::GlobalSearchInteractionTarget;
use crate::app::state::ImageViewerApp;
use crate::ui::components::settings_ui;
use crate::ui::theme;
use eframe::egui;
use std::time::Duration;

pub(crate) mod actions;
pub(crate) use actions::ts::invalidate as invalidate_ts_preview;
mod active_filters;
mod category_bar;
pub(crate) mod date_filter;
mod engine_picker;
mod everything_list;
mod filter_panel;
pub(crate) mod filters;
mod footer;
mod header;
mod index_status;
mod keyboard;
mod layout;
mod pagination;
mod query_dispatch;
mod result_row;
mod results_panel;
mod results_toolbar;
mod saved_searches;
mod scrollbar;
mod search_field;
mod search_status;
mod tagged_results;

/// A few screens of rows: small enough to reach the screen first. The worker
/// prefetches the rest of a full page right after it.
const INITIAL_PAGE_LIMIT: u32 = 100;
const BACKDROP_ALPHA: u8 = 72;
const SEARCH_LOADING_TIMEOUT_MS: u64 = 12_000;

pub(crate) fn modal_layer_id() -> egui::LayerId {
    egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new("global_search_modal"),
    )
}

/// A new search window starts with every drop-down closed.
pub(crate) fn reset_popups(ctx: &egui::Context) {
    filter_panel::close_popups(ctx);
}

/// Keep search state and its backdrop while showing a decision or requested errors.
pub fn render_global_search_overlay(
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    operations_over_search: bool,
) {
    saved_searches::receive(ctx, app);
    actions::ts::receive(ctx, app);
    if !app.global_search.active {
        return;
    }
    if app.global_search.suspended_for_drag {
        return;
    }

    let screen_rect = ctx.viewport_rect();

    // Full-screen interaction blocker + lighter backdrop.
    // This prevents click/drag/scroll leakage to the main app while modal is open.
    let mut backdrop_click = None;
    egui::Area::new(egui::Id::from("global_search_backdrop_area"))
        .fixed_pos(screen_rect.min)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            ui.set_min_size(screen_rect.size());

            let backdrop_rect = ui.max_rect();
            let backdrop_resp = ui.interact(
                backdrop_rect,
                ui.id().with("global_search_backdrop_interact"),
                egui::Sense::click_and_drag(),
            );

            ui.painter().rect_filled(
                backdrop_rect,
                0.0,
                egui::Color32::from_black_alpha(BACKDROP_ALPHA),
            );

            if backdrop_resp.clicked() {
                let popup_open = egui::Popup::is_any_open(ctx);
                if !popup_open && !app.context_menu.is_open {
                    if let Some(click_pos) = backdrop_resp.interact_pointer_pos() {
                        backdrop_click = Some(click_pos);
                    }
                }
            }
        });

    let popup_open = app.global_search.saved.popup.is_some();
    if !popup_open {
        keyboard::sync_input_focus(ctx, &mut app.global_search, operations_over_search);
    }
    if operations_over_search {
        return;
    }

    // Dismiss one layer at a time, keeping the search visible underneath.
    if popup_open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        saved_searches::back(ctx, &mut app.global_search);
    } else if !popup_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        if app.context_menu.is_open
            && app.context_menu.origin
                == crate::application::context_menu::ContextMenuOrigin::GlobalSearch
        {
            return;
        }
        if app.global_search.rename_state.take().is_some() {
            app.global_search.interaction_target = GlobalSearchInteractionTarget::Results;
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            return;
        }
        app.close_global_search();
        return;
    }

    if app
        .global_search
        .expire_search_if_due(Duration::from_millis(SEARCH_LOADING_TIMEOUT_MS))
    {
        log::warn!("[GLOBAL-SEARCH] Search watchdog released stuck loading state");
        let _ = app
            .global_search
            .sender
            .send(crate::workers::global_search_worker::GlobalSearchRequest::CheckStatus);
    }

    let modal_size = layout::modal_size(screen_rect);
    let mut close = false;
    let modal = layout::centered_modal_area(screen_rect).show(ctx, |ui| {
        let colors = theme::settings_colors(ui.ctx());
        let hover_color = theme::selection_hover_color(ui.ctx());
        ui.visuals_mut().selection.bg_fill = theme::selection_color(ui.ctx());
        ui.visuals_mut().selection.stroke =
            egui::Stroke::new(0.0, theme::selection_text_color(ui.ctx()));
        settings_ui::use_card_control_colors(ui, &colors);
        ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, colors.card_border);
        ui.visuals_mut().widgets.hovered.bg_stroke =
            egui::Stroke::new(1.0, theme::accent_color(ui.ctx()));
        ui.visuals_mut().widgets.active.bg_stroke =
            egui::Stroke::new(1.0, theme::accent_color(ui.ctx()));

        egui::Frame::new()
            .fill(theme::effects::overlay(ctx, colors.content))
            .stroke(egui::Stroke::new(1.0, colors.card_border))
            .corner_radius(layout::WINDOW_RADIUS)
            .shadow(egui::epaint::Shadow {
                spread: 4,
                blur: 24,
                color: egui::Color32::from_black_alpha(60),
                offset: [0, 8],
            })
            .show(ui, |ui| {
                ui.set_width(modal_size.x);
                ui.set_height(modal_size.y);
                if popup_open {
                    // Outside clicks dismiss the popup without activating a
                    // result or changing a filter in the same gesture.
                    let opacity = ui.opacity();
                    ui.disable();
                    ui.set_opacity(opacity);
                }
                ui.spacing_mut().item_spacing.y = 0.0;
                close = header::render(ui, app);
                layout::divider(ui);

                let filters_before = active_filters::FilterSnapshot::of(&app.global_search);
                let search_resp = egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: layout::PADDING_X as i8,
                        right: layout::PADDING_X as i8,
                        top: 12,
                        bottom: 8,
                    })
                    .show(ui, |ui| {
                        let response =
                            search_field::render(ui, app, layout::panel_fits(modal_size.x));
                        category_bar::render(ui, &mut app.global_search);
                        active_filters::render(ui, app);
                        response
                    })
                    .inner;
                query_dispatch::clear_while_empty(&mut app.global_search);
                layout::divider(ui);

                let footer_height = layout::FOOTER_HEIGHT + 1.0;
                let (body, _) = ui.allocate_exact_size(
                    egui::vec2(
                        ui.available_width(),
                        (ui.available_height() - footer_height).max(1.0),
                    ),
                    egui::Sense::hover(),
                );
                let (panel, results) =
                    layout::body_columns(body, app.global_search.view.filters_panel_visible);
                match panel {
                    Some(panel) => filter_panel::render(ui, app, panel),
                    None => filter_panel::close_popups(ctx),
                }
                filters_before.apply_changes(&mut app.global_search, ctx);

                query_dispatch::sync_everything_tags(app);
                query_dispatch::refilter_if_changed(&mut app.global_search, ctx);
                // Process this frame's edits and filters before dispatch.
                query_dispatch::dispatch_if_due(&mut app.global_search, ctx);
                if app.global_search.pending_query_dispatch_at.is_none() {
                    everything_list::follow_sort(&mut app.global_search, ctx);
                }
                everything_list::poll(&mut app.global_search);
                results_panel::render_results_panel(ui, app, ctx, results, hover_color);
                if let Some(trace) = app.global_search.first_page_to_render.take() {
                    trace.stage("page_rendered");
                }

                layout::divider(ui);
                footer::render(ui, app);
                if app.global_search.interaction_target
                    != GlobalSearchInteractionTarget::SearchInput
                    && search_resp.has_focus()
                {
                    search_resp.surrender_focus();
                }
            });
    });
    let outside = backdrop_click.is_some_and(|pos| !modal.response.rect.contains(pos));
    if close || (outside && !popup_open) {
        app.close_global_search();
    } else if app.global_search.active {
        saved_searches::render_popup(ctx, app);
    }
}
