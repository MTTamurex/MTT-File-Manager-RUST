use super::{
    active_files, format_duration, fraction, graph, presentation::*, CopyOperation, TransferMetrics,
};
use crate::ui::theme;
use eframe::egui::{self, RichText, Ui};
use mtt_copy_engine::PauseState;
use rust_i18n::t;
use std::{path::PathBuf, sync::atomic::Ordering::Relaxed};

pub(super) fn bar(ui: &mut Ui, value: Option<f32>, detail: &str) {
    let accent = theme::accent_color(ui.ctx());
    let size = egui::TextStyle::Heading.resolve(ui.style()).size;
    ui.horizontal(|ui| {
        if let Some(value) = value {
            ui.label(
                RichText::new(super::format_percent(value.into()))
                    .size(size)
                    .strong(),
            );
        } else {
            ui.spinner();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(egui::Label::new(RichText::new(detail).color(accent).strong()).truncate());
        });
    });
    if let Some(value) = value {
        ui.add_space(4.);
        ui.add(
            egui::ProgressBar::new(value)
                .desired_height(7.)
                .corner_radius(4.)
                .fill(accent),
        );
    }
    ui.add_space(5.);
}

pub(super) fn stat(ui: &mut Ui, label: &str, value: String) {
    ui.add(egui::Label::new(RichText::new(label).weak()).truncate());
    ui.add(egui::Label::new(RichText::new(value).strong()).truncate());
}

pub(super) fn cancel(ui: &mut Ui, job: &CopyOperation) {
    let cancel = ui.add_enabled(
        !job.progress.is_cancelled(),
        egui::Button::new(t!("copy_engine.cancel")),
    );
    if decision_clicked(ui, &cancel) {
        job.progress.cancel();
    }
}

pub(super) fn transfer(
    ui: &mut Ui,
    job: &CopyOperation,
    metrics: &TransferMetrics,
    active: &[PathBuf],
    selection: Selection<'_>,
) {
    let p = &job.progress;
    let copying = p.copying.load(Relaxed);
    let pause = p.pause_state();
    let running = copying && !p.is_cancelled() && pause == PauseState::Running;
    let work = super::TransferWork::read(job);
    let (done, total) = work.progress();
    let files = p.files_copied.load(Relaxed);
    let count = p.total_files.load(Relaxed);
    let transfer_total = work.transfer_total().filter(|&size| size > 0);
    let expanded_id = ui.make_persistent_id("transfer_details");
    let expanded = ui
        .data(|d| d.get_temp::<bool>(expanded_id))
        .unwrap_or(false);
    let speed = if running && work.show_transfer && metrics.speed > 0. {
        format!("{:.1} MiB/s", metrics.speed / 1_048_576.)
    } else {
        String::new()
    };
    let fraction =
        (copying && (total > 0 || count > 0)).then(|| fraction(done, total, files, count, false));
    bar(ui, fraction, &speed);
    ui.columns(2, |columns| {
        if count > 0 {
            let label = t!("operation_ui.files", done = files, total = count);
            columns[0].add(egui::Label::new(label).truncate());
        }
        let width = columns[1].available_width();
        let height = columns[1].text_style_height(&egui::TextStyle::Body);
        columns[1].allocate_ui_with_layout(
            egui::vec2(width, height),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                if let Some(eta) =
                    (running && work.show_transfer && transfer_total.is_some() && total > done)
                        .then(|| metrics.remaining(done, total))
                        .flatten()
                {
                    let text = format!("{}: {}", t!("copy_engine.remaining"), format_duration(eta));
                    ui.add(egui::Label::new(text).truncate());
                }
            },
        );
    });
    if work.verify && work.show_transfer {
        ui.horizontal_wrapped(|ui| {
            icon(ui, Icon::ShieldCheck, 16., theme::accent_color(ui.ctx()));
            ui.label(RichText::new(t!("copy_engine.verification_on")).strong())
                .on_hover_text(t!("copy_engine.verification_on_hint"));
            if let Some(size) = transfer_total {
                ui.label(t!(
                    "copy_engine.verified_amount",
                    done = format!("{:.1}", work.verified.min(size) as f64 / 1_048_576.),
                    total = format!("{:.1}", size as f64 / 1_048_576.)
                ));
            }
        });
    }
    if expanded && work.show_transfer {
        graph::render(ui, metrics);
    }
    ui.add_space(6.);
    paths(ui, job, selection);
    if expanded {
        if copying && !active.is_empty() {
            ui.scope(|ui| active_files::render_paths(ui, active));
        }
        ui.add_space(6.);
        let amount = work.show_transfer && total > 0;
        ui.columns(if amount { 2 } else { 1 }, |cols| {
            stat(
                &mut cols[0],
                &t!("copy_engine.elapsed"),
                format_duration(job.elapsed()),
            );
            if amount {
                let mut data = super::result::amount(work.transferred);
                if let Some(size) = transfer_total {
                    data.push_str(&format!(" / {}", super::result::amount(size)));
                }
                stat(&mut cols[1], &t!("operation_ui.data"), data);
            }
        });
    }
    let skipped = p.items_skipped.load(Relaxed);
    if skipped > 0 {
        ui.label(t!("operation_ui.skipped", count = skipped));
    }
    footer(ui, |ui| {
        cancel(ui, job);
        let label = if pause == PauseState::Running {
            t!("copy_engine.pause")
        } else {
            t!("copy_engine.resume")
        };
        let toggle = ui.add_enabled(!p.is_cancelled(), egui::Button::new(label));
        if decision_clicked(ui, &toggle) {
            if pause == PauseState::Running {
                p.pause();
            } else {
                p.resume();
            }
        }
        let label = if expanded {
            t!("operation_ui.less")
        } else {
            t!("operation_ui.more")
        };
        let available = ui.available_size_before_wrap().x;
        let toggle_details = ui
            .allocate_ui_with_layout(
                egui::vec2(available.max(28.), 32.),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| expander(ui, expanded_id, expanded, &label),
            )
            .inner;
        if toggle_details {
            ui.data_mut(|d| d.insert_temp(expanded_id, !expanded));
        }
    });
}
