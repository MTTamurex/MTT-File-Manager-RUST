//! Cleanup uses the original operations panel, including its own result and
//! progress layout, even when an MTT transfer is in the same window.
use super::{active_files, display_paths, progress, CopyOperation, OutcomeKind};
use crate::ui::theme;
use eframe::egui::{self, RichText, Ui};
use rust_i18n::t;
use std::{path::PathBuf, sync::atomic::Ordering::Relaxed, time::Duration};

fn row(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.weak(label);
        let text = display_paths::text(value);
        ui.add(egui::Label::new(text).truncate());
    });
}

fn duration(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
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

pub(super) fn card(ui: &mut Ui, job: &CopyOperation, paths: &[PathBuf]) -> bool {
    let deletion = job.deletion.as_ref().unwrap();
    let outcome = job.outcome();
    let kind = outcome.as_ref().map(|result| result.kind);
    let active = kind.is_none();
    let failures = deletion.failures.load(Relaxed);
    let removed = deletion.removed.load(Relaxed);
    let total = deletion.total.load(Relaxed);
    let status = match kind {
        Some(OutcomeKind::Completed) => t!("delete_engine.completed"),
        Some(OutcomeKind::Cancelled) => t!("delete_engine.cancelled_title"),
        Some(OutcomeKind::Failed) => t!("delete_engine.failed_title"),
        None if job.progress.is_cancelled() => t!("copy_engine.cancelling"),
        None if deletion.permanently => t!("delete_engine.deleting"),
        None => t!("delete_engine.recycling"),
    };
    let color = if failures > 0 || kind == Some(OutcomeKind::Failed) {
        ui.visuals().error_fg_color
    } else {
        theme::accent_color(ui.ctx())
    };
    let mut dismiss = false;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_min_width((ui.available_width() - 2.).max(0.));
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !active {
                    dismiss = ui
                        .small_button("×")
                        .on_hover_text(t!("copy_engine.dismiss"))
                        .clicked();
                }
                let label = RichText::new(status.as_ref()).strong().color(color);
                ui.add(egui::Label::new(label).truncate());
            });
        });
        ui.add_space(6.);
        if let Some(source) = &job.source_label {
            row(
                ui,
                &t!("copy_engine.source"),
                &source.localized(&rust_i18n::locale()),
            );
        }
        let (mode, count_label) = if deletion.permanently {
            (
                t!("delete_engine.permanent"),
                t!("delete_engine.permanent_count"),
            )
        } else {
            (
                t!("delete_engine.recycle_bin"),
                t!("delete_engine.recycled_count"),
            )
        };
        row(ui, &t!("delete_engine.mode"), &mode);
        if active {
            active_files::render_paths(ui, paths);
            if paths.is_empty() {
                // Cleanup keeps one current-item row between removals.
                ui.allocate_space(egui::vec2(
                    ui.available_width(),
                    ui.text_style_height(&egui::TextStyle::Body),
                ));
            }
        }
        ui.add_space(10.);
        ui.columns(2, |columns| {
            let time_label = if active {
                t!("copy_engine.elapsed")
            } else {
                t!("copy_engine.total_time")
            };
            progress::stat(&mut columns[0], &time_label, duration(job.elapsed()));
            progress::stat(&mut columns[1], &count_label, removed.to_string());
        });
        ui.add_space(8.);
        let complete = kind == Some(OutcomeKind::Completed);
        if total > 0 {
            let attempted = removed.saturating_add(failures);
            let fraction = if complete {
                1.
            } else {
                (attempted as f32 / total as f32).min(1.)
            };
            ui.add(
                egui::ProgressBar::new(fraction)
                    .fill(theme::accent_color(ui.ctx()))
                    .text(t!(
                        "delete_engine.progress_count",
                        completed = attempted,
                        total = total
                    )),
            );
        } else if active {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(t!("delete_engine.processing"));
            });
        } else if kind != Some(OutcomeKind::Cancelled) {
            ui.add(
                egui::ProgressBar::new(if complete { 1. } else { 0. })
                    .fill(theme::accent_color(ui.ctx()))
                    .text(status),
            );
        }
        if failures > 0 {
            ui.label(t!("delete_engine.failed", count = failures));
        }
        ui.add_space(6.);
        if active {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    progress::cancel(ui, job);
                });
            });
        }
        if let Some(message) = outcome.and_then(|result| result.message) {
            ui.add_space(6.);
            ui.label(message.localized(&rust_i18n::locale()));
        }
    });
    dismiss
}
