//! Non-modal copy/deletion dashboard, inheriting the application's theme.
mod active_files;
mod conflicts;
mod deletion;
mod deletion_counts;
mod display_paths;
mod graph;
pub(crate) mod indicator;
mod summary;
mod window;

use crate::app::copy_panel_state::TransferMetrics;
use crate::app::ImageViewerApp;
use crate::infrastructure::copy_engine::{CopyOperation, CopyRuntime, OutcomeKind};
use crate::ui::theme;
use eframe::egui::{self, RichText};
use mtt_copy_engine::PauseState;
use rust_i18n::t;
use std::sync::atomic::Ordering;
use std::time::Duration;

pub fn render(app: &mut ImageViewerApp, ctx: &egui::Context) {
    let _stage =
        crate::infrastructure::diagnostic_logger::navigation_trace::Stage::new("copy_dashboard");
    let mut jobs = app.file_operation_state.copy_runtime.jobs();
    dismiss_successful_transfers(
        &app.file_operation_state.copy_runtime,
        &mut jobs,
        app.explorer_preferences.auto_dismiss_successful_transfers,
        app.explorer_preferences.auto_dismiss_successful_deletions,
    );
    app.file_operation_state
        .copy_panel
        .metrics
        .retain(|id, _| jobs.iter().any(|(job, _)| job == id));
    if jobs.is_empty() {
        app.file_operation_state.copy_panel.restore();
        return;
    }
    // Keep counters and graph sampling current even while the panel is hidden.
    let mut reveal_confirmation = false;
    for (id, operation) in &jobs {
        let metrics = app
            .file_operation_state
            .copy_panel
            .metrics
            .entry(*id)
            .or_default();
        sample(operation, metrics);
        if operation.outcome().is_none() && !operation.progress.is_cancelled() {
            let request_id = operation
                .deletion
                .as_ref()
                .and_then(|deletion| deletion.confirmation.pending())
                .map(|request| request.id)
                .or_else(|| {
                    operation
                        .progress
                        .conflicts
                        .pending()
                        .map(|request| request.id)
                });
            if let Some(id) = request_id {
                if metrics.confirmation_seen != Some(id) {
                    metrics.confirmation_seen = Some(id);
                    reveal_confirmation = true;
                }
            }
        }
    }
    if jobs.iter().any(|(_, job)| job.outcome().is_none()) {
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    if reveal_confirmation {
        app.file_operation_state.copy_panel.restore();
    }
    if app.file_operation_state.copy_panel.minimized {
        return;
    }
    let dismissed = window::show(ctx, &jobs, &mut app.file_operation_state.copy_panel);
    for id in dismissed {
        app.file_operation_state.copy_runtime.dismiss(id);
        ctx.request_repaint();
    }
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

fn sample(operation: &CopyOperation, metrics: &mut TransferMetrics) {
    if operation.deletion.is_some() {
        return;
    }
    let progress = &operation.progress;
    // Verified copies keep the graph moving while files are read back.
    metrics.sample(
        progress.work().0,
        progress.active_elapsed(),
        operation.outcome().is_none()
            && progress.copying.load(Ordering::Relaxed)
            && !progress.is_cancelled()
            && progress.conflicts.pending().is_none()
            && progress.pause_state() == PauseState::Running,
    );
}

fn card(ui: &mut egui::Ui, operation: &CopyOperation, metrics: &mut TransferMetrics) -> bool {
    let paths = if let Some(deletion) = &operation.deletion {
        deletion.current()
    } else {
        operation.progress.active_files()
    };
    let paths = metrics.names.snapshot(paths, std::time::Instant::now());
    if operation.deletion.is_some() {
        deletion::card(ui, operation, &paths)
    } else {
        card_with_paths(ui, operation, metrics, &paths)
    }
}

/// Reminds that "Verify copies" is on, since it is what makes copies slower:
/// a tag filled with the theme's accent color, hard to overlook.
fn verification_badge(ui: &mut egui::Ui) {
    let fill = theme::accent_color(ui.ctx());
    let text = format!("✔ {}", t!("copy_engine.verification_on"));
    egui::Frame::new()
        .fill(fill)
        .corner_radius(egui::CornerRadius::same(4))
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(RichText::new(text).strong().color(text_on(fill)))
                    .selectable(false),
            );
        })
        .response
        .on_hover_text(t!("copy_engine.verification_on_hint"));
}

/// Black or white, whichever reads better on `fill`.
fn text_on(fill: egui::Color32) -> egui::Color32 {
    let luma =
        0.299 * f32::from(fill.r()) + 0.587 * f32::from(fill.g()) + 0.114 * f32::from(fill.b());
    if luma > 150.0 {
        egui::Color32::BLACK
    } else {
        egui::Color32::WHITE
    }
}

fn dismiss_button(ui: &mut egui::Ui) -> bool {
    ui.small_button("×")
        .on_hover_text(t!("copy_engine.dismiss"))
        .clicked()
}

fn card_with_paths(
    ui: &mut egui::Ui,
    operation: &CopyOperation,
    metrics: &mut TransferMetrics,
    active_paths: &[std::path::PathBuf],
) -> bool {
    let progress = &operation.progress;
    let outcome = operation.outcome();
    let active = outcome.is_none();
    let copying = progress.copying.load(Ordering::Relaxed);
    let cancelled = progress.is_cancelled();
    let pause = progress.pause_state();
    let bytes = progress.bytes_copied.load(Ordering::Relaxed);
    let total_bytes = progress.total_bytes.load(Ordering::Relaxed);
    let files = progress.files_copied.load(Ordering::Relaxed);
    let total_files = progress.total_files.load(Ordering::Relaxed);
    // Copying plus, for verified copies, reading every byte back.
    let (worked, work) = progress.work();
    let verify = progress.verify.load(Ordering::Relaxed);
    let mut dismissed = false;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_min_width((ui.available_width() - 2.0).max(0.0));
        if active && !cancelled {
            if let Some(request) = progress.conflicts.pending() {
                conflicts::render(ui, operation, &request);
                return;
            }
        }
        let status = match outcome.as_ref().map(|result| result.kind) {
            Some(OutcomeKind::Completed) if operation.moving => t!("move_engine.completed"),
            Some(OutcomeKind::Cancelled) if operation.moving => t!("move_engine.cancelled_title"),
            Some(OutcomeKind::Failed) if operation.moving => t!("move_engine.failed_title"),
            Some(OutcomeKind::Completed) => t!("copy_engine.completed"),
            Some(OutcomeKind::Cancelled) => t!("copy_engine.cancelled_title"),
            Some(OutcomeKind::Failed) => t!("copy_engine.failed_title"),
            None if cancelled => t!("copy_engine.cancelling"),
            None if pause == PauseState::Paused => t!("copy_engine.paused"),
            None if pause == PauseState::Pausing => t!("copy_engine.pausing"),
            None if copying && progress.verifying() => t!("copy_engine.verifying"),
            None if copying && operation.moving => t!("move_engine.moving"),
            None if copying => t!("copy_engine.copying"),
            None if operation.moving => t!("move_engine.preparing"),
            None => t!("copy_engine.preparing"),
        };
        let status_color = if outcome
            .as_ref()
            .is_some_and(|result| result.kind == OutcomeKind::Failed)
        {
            ui.visuals().error_fg_color
        } else {
            theme::accent_color(ui.ctx())
        };
        ui.horizontal(|ui| {
            if active && verify {
                verification_badge(ui);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !active {
                    dismissed = dismiss_button(ui);
                }
                ui.add(
                    egui::Label::new(RichText::new(status).strong().color(status_color)).truncate(),
                );
            });
        });
        ui.add_space(6.0);
        let source = if operation.sources.len() == 1 {
            operation.sources[0].display().to_string()
        } else {
            t!("copy_engine.source_count", count = operation.sources.len()).to_string()
        };
        path_row(ui, &t!("copy_engine.source"), &source, || {
            operation
                .sources
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join("\n")
        });
        path_row(
            ui,
            &t!("copy_engine.destination"),
            &operation.destination.display().to_string(),
            || operation.destination.display().to_string(),
        );
        if active {
            let workers = progress
                .telemetry
                .policy()
                .map_or(usize::MAX, |policy| policy.workers);
            active_files::render_paths(ui, active_paths, workers);
        }
        ui.add_space(10.0);
        ui.columns(2, |columns| {
            stat(
                &mut columns[0],
                &if active {
                    t!("copy_engine.elapsed")
                } else {
                    t!("copy_engine.total_time")
                },
                format_duration(operation.elapsed()),
            );
            let eta = if active && copying && !cancelled && pause == PauseState::Running {
                metrics.remaining(worked, work).map(format_duration)
            } else {
                None
            };
            stat(
                &mut columns[1],
                &t!("copy_engine.remaining"),
                eta.unwrap_or_else(|| "—".into()),
            );
        });
        ui.add_space(8.0);
        graph::render(ui, metrics);
        let completed = outcome
            .as_ref()
            .is_some_and(|result| result.kind == OutcomeKind::Completed);
        let fraction = fraction(worked, work, files, total_files, completed);
        ui.add_space(8.0);
        ui.add(
            egui::ProgressBar::new(fraction)
                .fill(theme::accent_color(ui.ctx()))
                .show_percentage(),
        );
        let folder_only_move = operation.moving
            && total_files == 0
            && total_bytes == 0
            && progress.directories_moved.load(Ordering::Relaxed) > 0;
        if !folder_only_move {
            ui.add(
                egui::Label::new(format!(
                    "{:.1} / {:.1} MiB",
                    bytes as f64 / 1_048_576.0,
                    total_bytes as f64 / 1_048_576.0
                ))
                .truncate(),
            );
            if verify {
                let verified = progress.bytes_verified.load(Ordering::Relaxed);
                ui.add(
                    egui::Label::new(t!(
                        "copy_engine.verified_amount",
                        done = format!("{:.1}", verified.min(total_bytes) as f64 / 1_048_576.0),
                        total = format!("{:.1}", total_bytes as f64 / 1_048_576.0)
                    ))
                    .truncate(),
                );
            }
        }
        ui.add_space(6.0);
        let skipped = progress.items_skipped.load(Ordering::Relaxed);
        if skipped > 0 {
            ui.label(t!("copy_engine.skipped", count = skipped));
        }
        if active {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(!cancelled, egui::Button::new(t!("copy_engine.cancel")))
                        .clicked()
                    {
                        progress.cancel();
                    }
                    let label = if pause == PauseState::Running {
                        t!("copy_engine.pause")
                    } else {
                        t!("copy_engine.resume")
                    };
                    if ui
                        .add_enabled(!cancelled, egui::Button::new(label))
                        .clicked()
                    {
                        if pause == PauseState::Running {
                            progress.pause();
                        } else {
                            progress.resume();
                        }
                    }
                });
            });
        }
        if let Some(message) = outcome.as_ref().and_then(|result| result.message.as_ref()) {
            ui.add_space(6.0);
            ui.label(message);
        }
    });
    dismissed
}

fn path_row(ui: &mut egui::Ui, label: &str, value: &str, tooltip: impl FnOnce() -> String) {
    ui.horizontal(|ui| {
        ui.weak(label);
        let response = ui.add(egui::Label::new(display_paths::text(value)).truncate());
        response.on_hover_ui(|ui| {
            ui.label(display_paths::text(&tooltip()));
        });
    });
}

fn stat(ui: &mut egui::Ui, label: &str, value: String) {
    ui.add(egui::Label::new(RichText::new(label).weak()).truncate());
    ui.add(egui::Label::new(RichText::new(&value).strong()).truncate())
        .on_hover_text(value);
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

fn format_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds >= 3600 {
        format!(
            "{} h {:02} min {:02} s",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{} min {:02} s", seconds / 60, seconds % 60)
    }
}

#[cfg(test)]
mod tests;
