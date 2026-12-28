//! Full copy-window layout, shared by the application and geometry regression tests.
use super::presentation::{Heading, Icon};
use crate::app::copy_panel_state::CopyPanelState;
use crate::infrastructure::copy_engine::CopyOperation;
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;
use std::sync::Arc;

const WINDOW_ID: &str = "mtt_copy_progress_panel";
pub(super) mod controls;

pub(super) fn has_focus(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused())
        .and_then(|id| ctx.read_response(id))
        .is_some_and(|button| button.layer_id.id == egui::Id::new(WINDOW_ID))
}

pub(crate) fn owns_tab(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(egui::Key::Tab)) && has_focus(ctx)
}

// Only a new request restores the panel. A manual restore refocuses the
// same request once, even when it belongs to an older operation.
fn decisions(
    jobs: &[(u64, Arc<CopyOperation>)],
    panel: &mut CopyPanelState,
) -> (usize, Option<u64>) {
    let mut waiting = 0;
    let mut reveal = None;
    let mut remaining = None;
    let mut still_waiting = false;
    panel.search_error_count = 0;
    for (id, job) in jobs {
        if let Some(outcome) = job.outcome() {
            panel.search_error_count += usize::from(outcome.has_error(job));
            continue;
        }
        if job.progress.is_cancelled() {
            continue;
        }
        let request = if let Some(deletion) = &job.deletion {
            deletion.confirmation.pending_info().map(|(id, _)| id)
        } else {
            job.progress.conflicts.pending().map(|request| request.id)
        };
        if let Some(request) = request {
            waiting += 1;
            remaining = Some(*id);
            still_waiting |= panel.revealed_decision == Some(*id);
            let metrics = panel.metrics.entry(*id).or_default();
            if metrics.confirmation_seen != Some(request) {
                metrics.confirmation_seen = Some(request);
                reveal = Some(*id);
            }
        }
    }
    if reveal.is_some() {
        panel.restore();
    } else if !still_waiting && !panel.minimized {
        reveal = remaining;
    }
    if reveal.is_some() || !still_waiting {
        panel.revealed_decision = reveal;
    }
    if !panel.minimized && std::mem::take(&mut panel.refocus_decision) {
        reveal = panel.revealed_decision;
    }
    (waiting, reveal)
}

#[cfg(test)]
pub(crate) fn show(
    ctx: &egui::Context,
    jobs: &[(u64, Arc<CopyOperation>)],
    panel: &mut CopyPanelState,
) -> Vec<u64> {
    show_with(ctx, jobs, panel, false, |ui, job, metrics, reveal| {
        super::card(ui, job, metrics, Default::default(), reveal)
    })
    .dismissed
}

#[derive(Default)]
pub(super) struct WindowOutput {
    pub dismissed: Vec<u64>,
    pub over_search: bool,
}

pub(super) fn show_with(
    ctx: &egui::Context,
    jobs: &[(u64, Arc<CopyOperation>)],
    panel: &mut CopyPanelState,
    search: bool,
    mut render_card: impl FnMut(
        &mut egui::Ui,
        &CopyOperation,
        &mut crate::app::copy_panel_state::TransferMetrics,
        bool,
    ) -> bool,
) -> WindowOutput {
    if jobs.is_empty() {
        return WindowOutput::default();
    }
    // A new decision requests focus even when its window is behind settings.
    // Leave it pending and restore Cancel for an already visible decision.
    if crate::ui::components::settings_window::backdrop_visible(ctx) {
        panel.refocus_decision = panel.revealed_decision.is_some();
        return WindowOutput::default();
    }
    let search_layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new(WINDOW_ID));
    // The previous modal layer can clear focus as the same widgets register
    // again in the normal window. Reclaim Cancel once on that transition.
    if !search && ctx.memory(|m| m.top_modal_layer() == Some(search_layer)) {
        panel.refocus_decision = panel.revealed_decision.is_some();
    }
    let (waiting, mut reveal) = decisions(jobs, panel);
    // Inline renames commit on focus loss. Keep the decision visible, but
    // wait for the editor to finish before giving Cancel keyboard focus.
    // Search has its own explicit suspension and restoration of editors.
    if reveal.is_some() && !search && ctx.text_edit_focused() {
        panel.refocus_decision = true;
        reveal = None;
    }
    if !search || panel.search_error_count == 0 {
        panel.search_errors_open = false;
    }
    if panel.minimized || (search && waiting == 0 && !panel.search_errors_open) {
        return WindowOutput::default();
    }
    // Opening an error from search must never let Close cancel unrelated work.
    // A pending decision still takes priority over the results.
    let failed;
    let jobs = if search && waiting == 0 {
        if super::presentation::consume_escape(ctx) {
            panel.search_errors_open = false;
            ctx.request_repaint();
            return WindowOutput::default();
        }
        failed = jobs
            .iter()
            .filter(|(_, job)| job.outcome().is_some_and(|o| o.has_error(job)))
            .cloned()
            .collect::<Vec<_>>();
        failed.as_slice()
    } else {
        jobs
    };
    let screen = ctx.viewport_rect();
    let prioritize_controls = waiting > 0 || (jobs.len() == 1 && jobs[0].1.deletion.is_some());
    let compact = prioritize_controls && screen.height() < 300.;
    let width = 520.0f32.min((screen.width() - 24.0).max(180.0));
    let newest_operation = jobs.iter().map(|(id, _)| *id).max();
    let center_operation = panel.pending_initial_center
        || newest_operation
            .is_some_and(|id| panel.last_centered_operation.is_none_or(|seen| id > seen));
    let saved_area = egui::AreaState::load(ctx, egui::Id::new(WINDOW_ID));
    let saved_pivot = saved_area.map_or(egui::Align2::CENTER_CENTER, |state| state.pivot);
    let mut dismissed = Vec::new();
    let colors = theme::settings_colors(ctx);
    let multiple = jobs.len() > 1;
    let heading = if multiple && waiting > 0 {
        Heading {
            title: format!("{} ({waiting})", t!("copy_engine.conflict_title")),
            icon: Icon::Warning,
            color: colors.warning,
        }
    } else if multiple {
        Heading {
            title: t!("operation_ui.panel", count = jobs.len()).into_owned(),
            icon: Icon::Layers,
            color: colors.icon,
        }
    } else {
        Heading::operation(ctx, &jobs[0].1)
    };
    let mut window = egui::Window::new(heading.title.as_str())
        .id(egui::Id::new(WINDOW_ID))
        .frame(
            egui::Frame::window(&ctx.global_style())
                .fill(crate::ui::theme::effects::overlay(ctx, colors.sidebar))
                .inner_margin(if compact { 6 } else { 12 })
                .corner_radius(8.),
        )
        .pivot(saved_pivot)
        .default_pos(screen.center())
        .default_width(width)
        // Let auto-shrinking content fit at large font scales instead of
        // clipping controls inside egui's default 420-point resize height.
        .default_height((screen.height() - 150.0).max(100.0))
        .max_width((screen.width() - 24.0).max(180.0))
        .min_width(width.min(320.0))
        .resizable(true)
        .title_bar(false);
    if search {
        // The search backdrop stays in the middle layer. Only the visible
        // operation window participates in keyboard navigation above it.
        ctx.memory_mut(|memory| memory.set_modal_layer(search_layer));
        window = window.order(search_layer.order);
    }
    if center_operation {
        panel.last_centered_operation = newest_operation;
        // A fresh area needs one placement after its initial sizing pass too.
        panel.pending_initial_center = saved_area.is_none_or(|state| state.size.is_none());
        // Center the actual, dynamically sized window, not an estimated height.
        // Disable dragging only for this placement frame so egui does not
        // restore the old title-drag position over current_pos().
        window = window
            .pivot(egui::Align2::CENTER_CENTER)
            .current_pos(screen.center())
            // The first layout can still carry an estimated/cached size.
            // Constrain the measured window next frame, not that estimate.
            .constrain(false)
            .movable(false);
        ctx.request_repaint();
    }
    let wrap_tab = waiting > 0 && owns_tab(ctx);
    window.show(ctx, |ui| {
        let active = jobs
            .iter()
            .any(|(_, operation)| operation.outcome().is_none());
        #[cfg(target_os = "windows")]
        if active {
            crate::ui::video_overlay::repaint_drag_preview_after(ui, super::PROGRESS_INTERVAL);
        }
        let close_id = controls::close_id(active, jobs);
        let (minimize, close) = controls::header(ui, &heading, active, close_id, || {
            super::summary::Summary::from_jobs(jobs, panel).map(|s| s.label())
        });
        if close {
            if active {
                for (_, operation) in jobs {
                    operation.close();
                }
                // Closed jobs are no longer dashboard/indicator entries. Their
                // workers remain alive to finish cancellation in the background.
                panel.restore();
            } else {
                dismissed.extend(jobs.iter().map(|(id, _)| *id));
            }
            ctx.request_repaint();
        } else if minimize {
            panel.minimize();
            ctx.request_repaint();
        }
        // Keep the decision or the single deletion's Cancel button in view
        // even if a previous card left a much smaller cached window height.
        let minimum = if compact {
            (screen.height() - 70.).clamp(64., 210.)
        } else if prioritize_controls {
            (screen.height() - 88.).clamp(64., 210.)
        } else {
            64.
        };
        super::presentation::reserve_scrollbar(ui);
        egui::ScrollArea::vertical()
            .min_scrolled_height(minimum)
            .max_height((screen.height() - 150.0).max(100.0).max(minimum))
            .show(ui, |ui| {
                for (index, (id, operation)) in jobs.iter().enumerate() {
                    if index > 0 {
                        ui.add_space(8.);
                    }
                    let reveal = reveal == Some(*id);
                    let frame = if multiple {
                        egui::Frame::new()
                            .fill(colors.card)
                            .corner_radius(7.)
                            .inner_margin(if compact {
                                egui::Margin::symmetric(6, 4)
                            } else {
                                egui::Margin::same(12)
                            })
                            .stroke(egui::Stroke::new(1., colors.card_border))
                    } else {
                        egui::Frame::NONE
                    };
                    let card = frame.show(ui, |ui| {
                        if multiple {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| Heading::operation(ctx, operation).show(ui, true));
                            ui.add_space(6.);
                        }
                        // The optional frame, heading and sibling order must never
                        // change a request's checkbox, focus or expansion identity.
                        let scope = egui::UiBuilder::new().id(egui::Id::new((WINDOW_ID, *id)));
                        ui.scope_builder(scope, |ui| {
                            render_card(
                                ui,
                                operation,
                                panel.metrics.entry(*id).or_default(),
                                reveal,
                            )
                        })
                        .inner
                    });
                    if reveal && ui.is_sizing_pass() {
                        // Reflow can move the footer by several lines. Wait for
                        // the actual width before setting the scroll offset.
                        panel.refocus_decision = true;
                    } else if reveal {
                        // On short viewports the footer can be below the fold.
                        let align = if card.response.rect.height() > ui.clip_rect().height() {
                            egui::Align::Max
                        } else {
                            egui::Align::Min
                        };
                        card.response.scroll_to_me_animation(
                            Some(align),
                            egui::style::ScrollAnimation::none(),
                        );
                    }
                    if card.inner {
                        dismissed.push(*id);
                    }
                }
            });
        // At the last button egui hands Tab to the next registered widget,
        // potentially a file view next frame. Wrap to a non-destructive control.
        if wrap_tab {
            ui.memory_mut(|m| {
                if m.focused().is_none() {
                    m.interested_in_focus(egui::Id::new(controls::MINIMIZE_ID), ui.layer_id());
                }
            });
        }
    });
    // The window owns input for the entire frame, even if Enter just minimized it.
    WindowOutput {
        dismissed,
        over_search: search,
    }
}

#[cfg(test)]
mod tests;
