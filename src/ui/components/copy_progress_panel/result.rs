use super::{deletion_counts::Counts, format_duration, presentation::*, progress::stat};
use crate::infrastructure::copy_engine::{CopyOperation, OperationText, Outcome, OutcomeKind};
use crate::ui::{components::settings_ui, theme};
use eframe::egui::{self, RichText, Ui};
use rust_i18n::t;
use std::sync::atomic::Ordering::Relaxed;
mod failed_items;

pub(super) fn amount(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.),
        1_048_576..1_073_741_824 => format!("{:.1} MiB", bytes as f64 / 1_048_576.),
        _ => format!("{:.1} GiB", bytes as f64 / 1_073_741_824.),
    }
}

fn diagnostics(
    job: &CopyOperation,
    outcome: &Outcome,
    processed: bool,
    failures: u64,
    retained: usize,
    locale: &str,
) -> String {
    let mut lines = Vec::new();
    if outcome.kind == OutcomeKind::Cancelled && processed {
        let key = if job.deletion.is_some() {
            "delete_engine.cancelled"
        } else if job.moving {
            "move_engine.cancelled"
        } else {
            "copy_engine.cancelled"
        };
        lines.push(t!(key, locale = locale).into_owned());
    }
    if failures > 0 {
        let key = if job.is_cleanup() {
            "cleanup.panel_skipped"
        } else {
            "delete_engine.failed"
        };
        lines.push(t!(key, locale = locale, count = failures).into_owned());
    }
    if retained > 0 {
        lines.push(t!("move_engine.retained", locale = locale, count = retained).into_owned());
    }
    if let Some(detail) = &outcome.message {
        lines.push(detail.localized_for_operation(locale, job.moving));
    }
    lines.join("\n")
}

fn summary_row(
    ui: &mut Ui,
    id: Icon,
    tone: egui::Color32,
    summary: String,
    unconfirmed: u64,
    pending: u64,
) {
    const TILE: f32 = 40.;
    let spacing = ui.spacing().item_spacing;
    let width = (ui.available_width() - TILE - spacing.x).max(1.);
    let wrap = |text: RichText| {
        egui::WidgetText::from(text).into_galley(
            ui,
            Some(egui::TextWrapMode::Wrap),
            width,
            egui::TextStyle::Body,
        )
    };
    let mut lines = vec![wrap(RichText::new(summary).strong())];
    if unconfirmed > 0 {
        lines.push(wrap(
            RichText::new(t!("operation_ui.unconfirmed", count = unconfirmed)).weak(),
        ));
    }
    if pending > 0 {
        lines.push(wrap(
            RichText::new(t!("operation_ui.pending", count = pending)).weak(),
        ));
    }
    // Center the whole text block, including wrapped lines and secondary counts.
    let height =
        lines.iter().map(|line| line.size().y).sum::<f32>() + spacing.y * (lines.len() - 1) as f32;
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), height.max(TILE)),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(TILE), egui::Sense::hover());
            ui.painter()
                .rect_filled(rect, 8., tone.gamma_multiply(0.14));
            settings_ui::paint_icon(ui.painter(), id, rect.center(), 24., tone);
            ui.allocate_ui_with_layout(
                egui::vec2(width, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    for line in lines {
                        ui.label(line);
                    }
                },
            );
        },
    );
}

pub(super) fn render(
    ui: &mut Ui,
    job: &CopyOperation,
    outcome: &Outcome,
    selection: Selection<'_>,
) -> bool {
    let colors = theme::settings_colors(ui.ctx());
    let p = &job.progress;
    let skipped = p.items_skipped.load(Relaxed);
    let copied = p.files_copied.load(Relaxed);
    let folders = p.directories_moved.load(Relaxed);
    let moved = p.files_moved.load(Relaxed);
    let retained = p.sources_retained.load(Relaxed);
    let work = super::TransferWork::read(job);
    let mut failures = 0;
    let mut pending = 0;
    let mut unconfirmed = 0;
    let (summary, processed) = if let Some(d) = &job.deletion {
        let mut counts = Counts::default();
        counts.include(d);
        failures = d.failures.load(Relaxed);
        let removed = counts.recycled.saturating_add(counts.permanent);
        let remaining = d
            .total
            .load(Relaxed)
            .saturating_sub(removed.saturating_add(failures));
        unconfirmed = d.unconfirmed.load(Relaxed).min(remaining);
        pending = remaining - unconfirmed;
        (counts.label(), removed > 0 || d.child_removed.load(Relaxed))
    } else {
        let total = p.total_files.load(Relaxed);
        let files = if job.moving { moved } else { copied };
        let created = p.directories_created.load(Relaxed);
        let mut labels = Vec::new();
        if files > 0 || total > 0 {
            let key = if job.moving {
                "operation_ui.moved"
            } else {
                "operation_ui.copied"
            };
            labels.push(t!(key, count = files).into_owned());
        }
        if folders > 0 {
            labels.push(t!("move_engine.folders_moved", count = folders).into_owned());
        }
        if outcome.kind != OutcomeKind::Completed && created > 0 {
            labels.push(t!("operation_ui.created_folders", count = created).into_owned());
        }
        if skipped > 0 {
            labels.push(t!("operation_ui.skipped", count = skipped).into_owned());
        }
        if total > files && outcome.kind != OutcomeKind::Completed {
            labels.push(t!("operation_ui.unfinished", count = total - files).into_owned());
        }
        if labels.is_empty() {
            labels.push(t!("operation_ui.selection", count = job.sources.len()).into_owned());
        }
        (
            labels.join(" · "),
            copied > 0
                || moved > 0
                || folders > 0
                || created > 0
                || work.copied > 0
                || retained > 0,
        )
    };
    let (id, tone) = match outcome.kind {
        OutcomeKind::Failed => (Icon::Close, colors.error),
        OutcomeKind::Cancelled if !processed && !outcome.has_error(job) && skipped == 0 => {
            (Icon::Close, colors.secondary)
        }
        OutcomeKind::Cancelled => (Icon::Warning, colors.warning),
        OutcomeKind::Completed if skipped > 0 || failures > 0 || retained > 0 => {
            (Icon::Warning, colors.warning)
        }
        OutcomeKind::Completed => (Icon::CheckCircle, colors.success),
    };
    summary_row(ui, id, tone, summary, unconfirmed, pending);
    ui.add_space(6.);
    let cleanup = job.deletion.as_ref().and_then(|d| {
        let report = d.cleanup.as_ref()?.get()?;
        Some((d.permanently, report))
    });
    let show_bytes = cleanup.is_some() || (work.show_transfer && work.transferred > 0);
    ui.columns(if show_bytes { 2 } else { 1 }, |cols| {
        stat(
            &mut cols[0],
            &t!("copy_engine.total_time"),
            format_duration(job.elapsed()),
        );
        if let Some((permanent, report)) = cleanup {
            let label = if permanent {
                t!("cleanup.space_freed")
            } else {
                t!("cleanup.recycled_size")
            };
            stat(
                &mut cols[1],
                &label,
                crate::infrastructure::windows::format_size(report.bytes),
            );
        } else if show_bytes {
            stat(
                &mut cols[1],
                &t!("operation_ui.data"),
                amount(work.transferred),
            );
        }
    });
    let message = diagnostics(
        job,
        outcome,
        processed,
        failures,
        retained,
        &rust_i18n::locale(),
    );
    if !message.is_empty() {
        ui.add_space(6.);
        egui::ScrollArea::vertical()
            .id_salt("diagnostics")
            .max_height(140.)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                notice(ui, tone, &message);
            });
        if let Some(OperationText::TransferFailures(items)) = &outcome.message {
            failed_items::show(ui, items);
        }
    }
    // A cancellation before any removal can have pending items and no warning.
    if let Some((_, report)) = cleanup {
        if !report.skipped.is_empty() {
            failed_items::cleanup(ui, &report.skipped);
        }
    }
    divider(ui);
    paths(ui, job, selection);
    let mut close = false;
    footer(ui, |ui| {
        let button = action(ui, &t!("operation_ui.close"), false, true)
            .on_hover_text(t!("copy_engine.dismiss"));
        close = decision_clicked(ui, &button);
    });
    close
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::copy_engine::CopyRuntime;

    #[test]
    fn changing_locale_rebuilds_warnings_without_losing_diagnostics() {
        let runtime = CopyRuntime::default();
        let job = runtime.start_move(vec!["source/file.txt".into()], "target".into());
        let copy = runtime.start(vec!["source/file.txt".into()], "target".into());
        job.finish(Outcome {
            kind: OutcomeKind::Cancelled,
            message: Some(OperationText::TransferFailures(
                ["source/a.txt", "source/b.txt"]
                    .map(|path| mtt_copy_engine::ItemFailure {
                        path: path.into(),
                        reason: "I/O".into(),
                    })
                    .into(),
            )),
        });
        let outcome = job.operation.outcome().unwrap();
        for locale in ["pt-BR", "en", "el", "ru", "zh-CN"] {
            let direct = Outcome {
                kind: OutcomeKind::Failed,
                message: Some(OperationText::TransferError("I/O".into())),
            };
            for (operation, title) in [
                (&job.operation, "move_engine.failed_title"),
                (&copy.operation, "copy_engine.error"),
            ] {
                assert_eq!(
                    diagnostics(operation, &direct, false, 0, 0, locale),
                    format!("{}: I/O", t!(title, locale = locale)),
                );
            }
            assert_eq!(
                diagnostics(&copy.operation, &outcome, false, 0, 0, locale),
                t!("copy_engine.failed", locale = locale, count = 2)
            );
            let error = t!("move_engine.failed", locale = locale, count = 2);
            assert!(error.contains('2'));
            let before = diagnostics(&job.operation, &outcome, false, 0, 0, locale);
            assert_eq!(before, error);
            let after = diagnostics(&job.operation, &outcome, true, 0, 1, locale);
            assert_eq!(
                after,
                format!(
                    "{}\n{}\n{error}",
                    t!("move_engine.cancelled", locale = locale),
                    t!("move_engine.retained", locale = locale, count = 1),
                )
            );
        }
    }

    #[test]
    fn recycle_bin_errors_are_localized_once_per_result() {
        let runtime = CopyRuntime::default();
        let job = runtime.start_delete_with_label(
            Vec::new(),
            true,
            Some(OperationText::Key("delete_engine.recycle_bin")),
        );
        job.finish(Outcome {
            kind: OutcomeKind::Failed,
            message: Some(OperationText::RecycleBin {
                error: Some(("operations.empty_recycle_bin_failed", "I/O".into())),
                unconfirmed: true,
            }),
        });
        let outcome = job.operation.outcome().unwrap();
        for locale in ["pt-BR", "en", "el", "ru", "zh-CN"] {
            let message = diagnostics(&job.operation, &outcome, false, 1, 0, locale);
            assert_eq!(
                message,
                format!(
                    "{}\n{}\n{}",
                    t!("delete_engine.failed", locale = locale, count = 1),
                    t!(
                        "operations.empty_recycle_bin_failed",
                        locale = locale,
                        error = "I/O"
                    ),
                    t!("operations.empty_recycle_bin_unconfirmed", locale = locale),
                )
            );
            assert_eq!(
                job.operation
                    .source_label
                    .as_ref()
                    .unwrap()
                    .localized(locale),
                t!("delete_engine.recycle_bin", locale = locale)
            );
        }
    }
}
