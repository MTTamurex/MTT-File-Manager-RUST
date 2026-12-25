use super::{deletion_counts::Counts, format_duration, presentation::*, progress, result};
use crate::infrastructure::copy_engine::CopyOperation;
#[cfg(test)]
use crate::infrastructure::copy_engine::OutcomeKind;
use eframe::egui;
use rust_i18n::t;
use std::{path::PathBuf, sync::atomic::Ordering};
mod confirmation;

pub(super) fn card(
    ui: &mut egui::Ui,
    job: &CopyOperation,
    active: &[PathBuf],
    selection: Selection<'_>,
    reveal: bool,
) -> bool {
    if let Some(outcome) = job.outcome() {
        return result::render(ui, job, &outcome, selection);
    }
    let d = job.deletion.as_ref().unwrap();
    if !job.progress.is_cancelled() {
        if let Some(request) = d.confirmation.pending() {
            ui.push_id(("confirmation", request.id), |ui| {
                confirmation::render(ui, job, &request, selection, reveal)
            });
            return false;
        }
    }
    let mut counts = Counts::default();
    counts.include(d);
    let failures = d.failures.load(Ordering::Relaxed);
    let total = d.total.load(Ordering::Relaxed);
    let attempted = counts
        .permanent
        .saturating_add(counts.recycled)
        .saturating_add(failures);
    let detail = if total > 0 {
        t!("operation_ui.items", done = attempted, total = total).into_owned()
    } else {
        counts.label()
    };
    progress::bar(
        ui,
        (total > 0).then(|| (attempted as f32 / total as f32).min(1.)),
        &detail,
    );
    ui.horizontal_wrapped(|ui| {
        ui.weak(t!("copy_engine.elapsed"));
        ui.label(format_duration(job.elapsed()));
        if total > 0 && counts.has_permanent && counts.has_recycle {
            ui.label(counts.label());
        }
        if d.cleanup.is_some() && failures > 0 {
            let skipped = t!("operation_ui.skipped", count = failures);
            ui.add(egui::Label::new(skipped).truncate());
        }
    });
    if d.cleanup.is_none() && failures > 0 {
        ui.label(t!("delete_engine.failed", count = failures));
    }
    if ui.clip_rect().height() >= 210. {
        ui.add_space(6.);
    }
    paths(ui, job, selection);
    if let Some(path) = active.first() {
        item_row(
            ui,
            &t!("operation_ui.current"),
            path,
            selection.known_type(path),
        );
    } else if d.cleanup.is_some() {
        // Reserve the current-item row while the first path is being prepared.
        let height = ui.text_style_height(&egui::TextStyle::Body);
        ui.allocate_space(egui::vec2(
            0.,
            height.max(ui.spacing().interact_size.y).max(16.),
        ));
    }
    // Keep a pending click and keyboard focus across progress updates.
    let controls = egui::UiBuilder::new().id(ui.make_persistent_id("deletion_progress_actions"));
    ui.scope_builder(controls, |ui| footer(ui, |ui| progress::cancel(ui, job)));
    false
}

#[cfg(test)]
mod tests;
