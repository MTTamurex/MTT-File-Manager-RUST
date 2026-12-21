//! Dialogs over the General tab, as Windows shows them: Advanced Attributes
//! and the folder "apply to contents too?" confirmation.
use super::widgets;
use super::window::Intent;
use crate::app::properties::model::{AttributeChoice, Dialog, WindowModel};
use eframe::egui;
use rust_i18n::t;

pub fn show(ctx: &egui::Context, model: &mut WindowModel, intents: &mut Vec<Intent>) {
    let Some(dialog) = model.dialog else {
        return;
    };
    let mut next = Some(dialog);
    let modal = crate::ui::theme::effects::modal(ctx, egui::Id::new("properties_dialog"));
    modal.show(ctx, |ui| {
        ui.set_width(360.0);
        next = match dialog {
            Dialog::Advanced(choice) => advanced(ui, model, choice),
            Dialog::ConfirmScope { recursive, close } => {
                confirm_scope(ui, model, recursive, close, intents)
            }
        };
    });
    model.dialog = next;
}

fn advanced(
    ui: &mut egui::Ui,
    model: &mut WindowModel,
    mut choice: AttributeChoice,
) -> Option<Dialog> {
    let infos = model.general.ready().cloned().unwrap_or_default();
    let folder = infos.iter().all(|info| info.is_dir);
    ui.heading(t!("properties.advanced_title"));
    ui.add_space(6.0);
    ui.label(if folder {
        t!("properties.advanced_intro_folder")
    } else {
        t!("properties.advanced_intro_file")
    });
    ui.add_space(10.0);
    ui.label(egui::RichText::new(t!("properties.advanced_file_attributes")).strong());
    ui.indent("properties_advanced_file", |ui| {
        widgets::tri_checkbox(ui, &mut choice.archive, &t!("properties.archive"));
        widgets::tri_checkbox(ui, &mut choice.indexed, &t!("properties.indexed"));
    });
    let all = |get: fn(
        &crate::infrastructure::windows::file_properties::general::GeneralInfo,
    ) -> bool| { !infos.is_empty() && infos.iter().all(get) };
    let (compression, encryption) = (
        all(|i| i.support.compression),
        all(|i| i.support.encryption),
    );
    if compression || encryption {
        ui.add_space(10.0);
        ui.label(egui::RichText::new(t!("properties.advanced_compress_encrypt")).strong());
        ui.indent("properties_advanced_storage", |ui| {
            let (compressed, encrypted) = (choice.compressed, choice.encrypted);
            if compression {
                widgets::tri_checkbox(ui, &mut choice.compressed, &t!("properties.compressed"));
            }
            if encryption {
                widgets::tri_checkbox(ui, &mut choice.encrypted, &t!("properties.encrypted"));
            }
            // The two exclude each other.
            if choice.compressed == Some(true) && compressed != Some(true) {
                choice.encrypted = Some(false);
            }
            if choice.encrypted == Some(true) && encrypted != Some(true) {
                choice.compressed = Some(false);
            }
        });
    }
    ui.add_space(14.0);
    let mut next = Some(Dialog::Advanced(choice));
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if widgets::button(ui, &t!("properties.cancel"), true) {
            next = None;
        }
        if widgets::button(ui, &t!("properties.ok"), true) {
            let edits = &mut model.edits.attributes;
            edits.archive = choice.archive;
            edits.indexed = choice.indexed;
            edits.compressed = choice.compressed;
            edits.encrypted = choice.encrypted;
            next = None;
        }
    });
    next
}

fn confirm_scope(
    ui: &mut egui::Ui,
    model: &mut WindowModel,
    mut recursive: bool,
    close: bool,
    intents: &mut Vec<Intent>,
) -> Option<Dialog> {
    ui.heading(t!("properties.confirm_title"));
    ui.add_space(6.0);
    ui.label(t!("properties.confirm_intro"));
    ui.indent("properties_confirm_changes", |ui| {
        for change in change_names(model) {
            ui.label(change);
        }
    });
    ui.add_space(8.0);
    ui.add(egui::Label::new(t!("properties.confirm_question")).wrap());
    ui.add_space(8.0);
    ui.radio_value(&mut recursive, false, t!("properties.confirm_folder_only"));
    ui.radio_value(&mut recursive, true, t!("properties.confirm_recursive"));
    ui.add_space(14.0);
    let mut next = Some(Dialog::ConfirmScope { recursive, close });
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if widgets::button(ui, &t!("properties.cancel"), true) {
            next = None;
        }
        if widgets::button(ui, &t!("properties.ok"), true) {
            intents.push(Intent::Apply { recursive });
            model.close_when_applied = close;
            next = None;
        }
    });
    next
}

/// "Set hidden", "Clear read-only"… for the changed attributes.
fn change_names(model: &WindowModel) -> Vec<String> {
    let change = model
        .edits
        .attributes
        .change_from(&model.baseline.attributes);
    [
        (change.read_only, t!("properties.read_only")),
        (change.hidden, t!("properties.hidden")),
        (change.archive, t!("properties.attribute_archive")),
        (change.indexed, t!("properties.attribute_indexed")),
        (change.compressed, t!("properties.attribute_compressed")),
        (change.encrypted, t!("properties.attribute_encrypted")),
    ]
    .into_iter()
    .filter_map(|(value, name)| {
        value.map(|on| {
            if on {
                t!("properties.change_set", name = name).to_string()
            } else {
                t!("properties.change_clear", name = name).to_string()
            }
        })
    })
    .collect()
}
