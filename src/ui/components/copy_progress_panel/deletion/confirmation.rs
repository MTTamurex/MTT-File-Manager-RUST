//! Confirmation is part of the operation card, never a native modal dialog.
use super::super::presentation;
use crate::infrastructure::copy_engine::CopyOperation;
use crate::infrastructure::delete_engine::confirmation::{Kind, Request};
use crate::ui::theme;
use eframe::egui::{self, Ui};
use rust_i18n::t;

fn prompt(
    ui: &mut Ui,
    operation: &CopyOperation,
    request: &Request,
    selection: presentation::Selection<'_>,
    compact: bool,
) {
    let selection = selection.for_delete_confirmation();
    let message = match request.kind {
        Kind::Permanent | Kind::SelectedRecycleBinItems if request.total == 1 => {
            t!("operation_ui.delete_one")
        }
        Kind::Permanent | Kind::SelectedRecycleBinItems => {
            t!("operation_ui.delete_many", count = request.total)
        }
        Kind::Recycle if request.total == 1 => t!("operation_ui.recycle_one"),
        Kind::Recycle => t!("delete_engine.recycle_confirm", count = request.paths.len()),
        Kind::RecycleUnavailable => t!("delete_engine.fallback_confirm"),
        Kind::EmptyRecycleBin => t!("operation_ui.empty", count = request.total),
    };
    if compact {
        ui.spacing_mut().item_spacing.y = 2.;
        ui.label(egui::RichText::new(message).strong());
        presentation::item_name(ui, &request.paths[0], selection);
        // Allow eight wrapped lines plus the button row and card margins.
        // The question already explains why the Recycle Bin is unavailable.
        let line = ui.text_style_height(&egui::TextStyle::Body);
        let warning =
            if ui.available_width() < 21. * line && ui.clip_rect().height() < 8. * line + 52. {
                ui.style_mut().override_text_style = Some(egui::TextStyle::Small);
                t!("operation_ui.irreversible")
            } else {
                t!("operation_ui.bypass")
            };
        ui.colored_label(theme::settings_colors(ui.ctx()).error, warning);
        return;
    }
    let warning = match request.kind {
        Kind::Recycle => None,
        Kind::EmptyRecycleBin | Kind::SelectedRecycleBinItems => {
            Some(t!("operation_ui.irreversible"))
        }
        _ => Some(t!("operation_ui.bypass")),
    };
    let source_label = operation
        .source_label
        .as_ref()
        .map(|label| label.localized(&rust_i18n::locale()));
    presentation::confirmation(
        ui,
        &message,
        warning.as_deref(),
        &request.paths,
        None,
        source_label
            .as_deref()
            .map(std::path::Path::new)
            .or(request.parent.as_deref()),
        selection,
    );
}

pub(super) fn render(
    ui: &mut Ui,
    operation: &CopyOperation,
    request: &Request,
    selection: presentation::Selection<'_>,
    reveal: bool,
) {
    let deletion = operation.deletion.as_ref().unwrap();
    let permanent = request.kind != Kind::Recycle;
    let fallback = request.kind == Kind::RecycleUnavailable;
    // The recycler asks about one unavailable item at a time. On a short
    // viewport spend the available height on that item, the warning and scope.
    let compact = fallback && request.paths.len() == 1 && ui.clip_rect().height() < 360.;
    let prompt = ui.scope(|ui| {
        prompt(ui, operation, request, selection, compact);
        if !fallback {
            return (false, false);
        }
        if !compact {
            ui.add_space(8.);
        }
        presentation::decision_scope(ui, request.id, &t!("delete_engine.apply_to_remaining"))
    });
    let (apply_to_remaining, scope_had_focus) = prompt.inner;
    let prompt_visible = !fallback
        || ui
            .clip_rect()
            .intersect(ui.ctx().viewport_rect())
            .contains_rect(prompt.response.rect);
    if !compact {
        if fallback {
            ui.add_space(12.);
        }
        presentation::divider(ui);
    }
    let actions = |ui: &mut Ui| {
        let label = match request.kind {
            Kind::Recycle => t!("delete_engine.confirm_recycle"),
            Kind::EmptyRecycleBin => t!("delete_engine.confirm_empty_recycle_bin"),
            _ => t!("delete_engine.confirm_permanent"),
        };
        let confirm = presentation::action(
            ui,
            &label,
            permanent,
            prompt_visible && !operation.progress.is_cancelled(),
        );
        let cancel = ui.button(t!("copy_engine.cancel"));
        if reveal {
            cancel.request_focus();
        }
        let escape = (presentation::had_visible_focus(ui, &cancel)
            || presentation::had_visible_focus(ui, &confirm)
            || scope_had_focus)
            && presentation::consume_escape(ui.ctx());
        if presentation::decision_clicked(ui, &cancel) || escape {
            operation.progress.cancel();
            deletion.confirmation.respond(request.id, false);
        } else if !reveal && presentation::decision_clicked(ui, &confirm) {
            deletion
                .confirmation
                .respond_with_scope(request.id, true, apply_to_remaining);
        }
    };
    // Keep the same focused control across compact/regular layout changes.
    let controls = egui::UiBuilder::new().id(ui.make_persistent_id("deletion_actions"));
    ui.scope_builder(controls, |ui| presentation::button_row(ui, actions));
    if !compact {
        ui.add_space(4.);
    }
}
