//! Non-modal MTT dashboard. Rendering never drives job execution or sampling.
mod active_files;
mod conflicts;
mod deletion;
mod deletion_counts;
mod display_paths;
mod graph;
pub(crate) mod indicator;
pub(super) mod presentation;
mod progress;
mod result;
mod summary;
mod window;
mod work;

pub(crate) use presentation::filter_held_keys;
#[cfg(test)]
pub(crate) use window::show as show_for_test;
pub(crate) use window::{has_focus, owns_tab};

use crate::app::copy_panel_state::{
    selection::{Snapshot, Sources},
    CopyPanelState, TransferMetrics,
};
use crate::app::ImageViewerApp;
use crate::infrastructure::copy_engine::{CopyOperation, CopyRuntime, OutcomeKind};
use eframe::egui;
use mtt_copy_engine::PauseState;
use rust_i18n::t;
use std::sync::atomic::Ordering;
use std::time::Duration;
use work::TransferWork;

const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

fn panel_jobs(
    ctx: &egui::Context,
    runtime: &CopyRuntime,
    panel: &mut CopyPanelState,
    dismiss_transfers: bool,
    dismiss_deletions: bool,
) -> Vec<(u64, std::sync::Arc<CopyOperation>)> {
    let mut jobs = runtime.jobs();
    dismiss_successful_transfers(runtime, &mut jobs, dismiss_transfers, dismiss_deletions);
    panel
        .metrics
        .retain(|id, _| jobs.iter().any(|(job, _)| job == id));
    if jobs.is_empty() {
        panel.restore();
        panel.revealed_decision = None;
        panel.search_error_count = 0;
        panel.search_errors_open = false;
    } else if jobs.iter().any(|(_, job)| job.outcome().is_none()) {
        ctx.request_repaint_after(PROGRESS_INTERVAL);
    }
    jobs
}

/// The standalone viewer has no directory listing or search overlay.
pub(crate) fn render_viewer_deletions(
    ctx: &egui::Context,
    runtime: &CopyRuntime,
    panel: &mut CopyPanelState,
    auto_dismiss: bool,
) {
    let jobs = panel_jobs(ctx, runtime, panel, false, auto_dismiss);
    for id in window::show(ctx, &jobs, panel) {
        runtime.dismiss(id);
        ctx.request_repaint();
    }
}

/// Returns whether the dashboard owns the global search overlay this frame.
pub fn render(app: &mut ImageViewerApp, ctx: &egui::Context) -> bool {
    let _stage =
        crate::infrastructure::diagnostic_logger::navigation_trace::Stage::new("copy_dashboard");
    let jobs = panel_jobs(
        ctx,
        &app.file_operation_state.copy_runtime,
        &mut app.file_operation_state.copy_panel,
        app.explorer_preferences.auto_dismiss_successful_transfers,
        app.explorer_preferences.auto_dismiss_successful_deletions,
    );
    if jobs.is_empty() {
        return false;
    }
    // Keep counters and graph sampling current even while the panel is hidden.
    for (id, operation) in &jobs {
        let capture = !operation.sources.is_empty()
            && !app.file_operation_state.copy_panel.metrics.contains_key(id);
        let selection = capture.then(|| Snapshot::capture(app, Sources::Job(operation.clone())));
        let metrics = app
            .file_operation_state
            .copy_panel
            .metrics
            .entry(*id)
            .or_default();
        if selection.is_some() {
            metrics.selection = selection;
        }
        if operation.deletion.is_none() {
            sample(operation, metrics, operation.progress.active_elapsed());
        }
    }
    let panel = &mut app.file_operation_state.copy_panel;
    if app.pending_tag_cascade.is_some()
        || app.pending_drag_move_confirmation.is_some()
        || app.command_palette.active
        || app.tab_dialog.is_some()
        || app.folder_with_selection.is_some()
        || app.extract_all_dialog.is_some()
        || app.cleanup_state.is_open()
    {
        // Defer new requests and restore safe focus when the modal goes away.
        panel.refocus_decision = panel.revealed_decision.is_some();
        return false;
    }
    let search = app.global_search.active && !app.global_search.suspended_for_drag;
    let visible = presentation::visible_entries(
        &app.items,
        app.visible_index_range,
        app.group_projection
            .is_grouped()
            .then_some(&app.visible_group_paths),
    );
    let listing = presentation::Selection::from_listing(&visible, &app.folder_size_state);
    let window = window::show_with(ctx, &jobs, panel, search, |ui, job, metrics, reveal| {
        card(ui, job, metrics, listing, reveal)
    });
    for id in window.dismissed {
        app.file_operation_state.copy_runtime.dismiss(id);
        ctx.request_repaint();
    }
    window.over_search
}

fn dismiss_successful_transfers(
    runtime: &CopyRuntime,
    jobs: &mut Vec<(u64, std::sync::Arc<CopyOperation>)>,
    dismiss_transfers: bool,
    dismiss_deletions: bool,
) {
    if !dismiss_transfers && !dismiss_deletions {
        return;
    }
    jobs.retain(|(id, operation)| {
        let enabled = if operation.deletion.is_some() {
            dismiss_deletions
        } else {
            dismiss_transfers
        };
        let completed_successfully = enabled
            && operation
                .outcome()
                .is_some_and(|outcome| outcome.kind == OutcomeKind::Completed);
        if completed_successfully {
            runtime.dismiss(*id);
        }
        !completed_successfully
    });
}

fn sample(operation: &CopyOperation, metrics: &mut TransferMetrics, elapsed: Duration) {
    let progress = &operation.progress;
    // Neither counter rolls back when an unpublished file is discarded.
    metrics.sample(
        progress
            .telemetry
            .transferred
            .load(Ordering::Relaxed)
            .saturating_add(progress.telemetry.read_back.load(Ordering::Relaxed)),
        elapsed,
        operation.outcome().is_none()
            && progress.copying.load(Ordering::Relaxed)
            && !progress.is_cancelled()
            && progress.conflicts.pending().is_none()
            && progress.pause_state() == PauseState::Running,
    );
}

fn card(
    ui: &mut egui::Ui,
    operation: &CopyOperation,
    metrics: &mut TransferMetrics,
    listing: presentation::Selection<'_>,
    reveal: bool,
) -> bool {
    let now = std::time::Instant::now();
    let paths = if let Some(deletion) = &operation.deletion {
        metrics.names.snapshot(deletion.current(), now)
    } else {
        active_files::snapshot(ui, metrics, operation.progress.active_files(), now)
    };
    card_with_paths(ui, operation, metrics, &paths, listing, reveal)
}

fn card_with_paths(
    ui: &mut egui::Ui,
    operation: &CopyOperation,
    metrics: &TransferMetrics,
    paths: &[std::path::PathBuf],
    listing: presentation::Selection<'_>,
    reveal: bool,
) -> bool {
    let selection = listing.with_snapshot(metrics.selection.as_ref());
    if operation.deletion.is_some() {
        return deletion::card(ui, operation, paths, selection, reveal);
    }
    if let Some(outcome) = operation.outcome() {
        return result::render(ui, operation, &outcome, selection);
    }
    if !operation.progress.is_cancelled() {
        if let Some(request) = operation.progress.conflicts.pending() {
            ui.push_id(("conflict", request.id), |ui| {
                conflicts::render(ui, operation, &request, selection, reveal)
            });
            return false;
        }
    }
    progress::transfer(ui, operation, metrics, paths, selection);
    false
}

fn fraction(bytes: u64, total: u64, files: usize, total_files: usize, completed: bool) -> f32 {
    if completed {
        1.0
    } else if total > 0 {
        (bytes as f64 / total as f64).clamp(0.0, 1.0) as f32
    } else if total_files > 0 {
        (files as f64 / total_files as f64).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

fn format_percent(fraction: f64) -> String {
    // Rounding must not show 100% while items are still pending.
    let percent = if fraction < 1.0 {
        (fraction * 100.).min(99.)
    } else {
        100.
    };
    format!("{percent:.0}%")
}

pub(super) fn format_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds == 0 && !duration.is_zero() {
        return format!("< 1 {}", t!("operation_ui.second"));
    }
    let mut parts = Vec::with_capacity(3);
    if seconds >= 3600 {
        parts.push(format!("{} {}", seconds / 3600, t!("operation_ui.hour")));
    }
    if !(seconds / 60).is_multiple_of(60) {
        parts.push(format!(
            "{} {}",
            seconds / 60 % 60,
            t!("operation_ui.minute")
        ));
    }
    if !seconds.is_multiple_of(60) || seconds == 0 {
        parts.push(format!("{} {}", seconds % 60, t!("operation_ui.second")));
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests;
