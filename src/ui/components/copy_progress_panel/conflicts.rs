//! Conflict controls never probe the filesystem on the UI thread.
use super::presentation::{self, path_row, Icon};
use crate::infrastructure::copy_engine::CopyOperation;
use eframe::egui::{self, RichText};
use mtt_copy_engine::conflicts::{Conflict, ConflictAction, ConflictKind};
use rust_i18n::t;

pub(super) fn render(
    ui: &mut egui::Ui,
    operation: &CopyOperation,
    request: &Conflict,
    selection: presentation::Selection<'_>,
    reveal: bool,
) {
    let progress = &operation.progress;
    let question = match request.kind {
        ConflictKind::File => t!("copy_engine.file_conflict"),
        ConflictKind::Directory => t!("copy_engine.folder_conflict"),
        ConflictKind::TypeMismatch => t!("copy_engine.type_conflict"),
        ConflictKind::SamePath => t!("copy_engine.self_conflict"),
        ConflictKind::Queued => t!("copy_engine.queued_conflict"),
    };
    ui.label(RichText::new(question).strong());
    let name = request
        .destination
        .file_name()
        .unwrap_or(request.destination.as_os_str())
        .to_string_lossy();
    ui.add(presentation::filename_label(RichText::new(name).strong()))
        .on_hover_text(super::display_paths::text(
            &request.destination.display().to_string(),
        ));
    ui.add_space(12.0);
    let is_dir = match request.kind {
        ConflictKind::File => Some(false),
        ConflictKind::Directory => Some(true),
        _ => selection.known_type(&request.source),
    };
    presentation::item_row(ui, &t!("copy_engine.source"), &request.source, is_dir);
    path_row(
        ui,
        Icon::Transfer,
        &t!("copy_engine.destination"),
        &request.destination,
    );
    ui.add_space(12.0);
    let (all, mut focused) =
        presentation::decision_scope(ui, request.id, &t!("copy_engine.apply_conflicts"));
    ui.add_space(12.0);
    let mut action = None;
    presentation::footer(ui, |ui| {
        for (choice, label) in [
            (ConflictAction::Skip, t!("copy_engine.skip")),
            (ConflictAction::KeepBoth, t!("copy_engine.keep_both")),
            (ConflictAction::Merge, t!("copy_engine.merge")),
            (ConflictAction::Replace, t!("copy_engine.replace")),
        ]
        .into_iter()
        .rev()
        {
            if !request.allows(choice) {
                continue;
            }
            let button = if matches!(choice, ConflictAction::Replace | ConflictAction::Merge) {
                presentation::action(
                    ui,
                    &label,
                    choice == ConflictAction::Replace,
                    !progress.is_cancelled(),
                )
            } else {
                ui.add_enabled(!progress.is_cancelled(), egui::Button::new(label))
            };
            focused |= presentation::had_visible_focus(ui, &button);
            if !reveal && presentation::decision_clicked(ui, &button) {
                action = Some(choice);
            }
        }
        let cancel = ui.button(t!("copy_engine.cancel"));
        if reveal {
            cancel.request_focus();
        }
        focused |= presentation::had_visible_focus(ui, &cancel);
        if presentation::decision_clicked(ui, &cancel) {
            action = Some(ConflictAction::Cancel);
        }
    });
    if focused && presentation::consume_escape(ui.ctx()) {
        action = Some(ConflictAction::Cancel);
    }
    if let Some(action) = action {
        if action == ConflictAction::Cancel {
            progress.cancel();
        }
        progress.conflicts.respond(request.id, action, all);
    }
}

#[cfg(test)]
mod tests;
