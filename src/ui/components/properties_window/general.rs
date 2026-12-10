//! General tab of files, folders and multi-selections, as the Windows sheet
//! arranges it.
use super::widgets::{self, contents_text, date_text, grid, row, separator, size_text};
use super::window::Intent;
use crate::app::properties::model::{Dialog, Load, WindowModel};
use crate::infrastructure::windows::file_properties::general::GeneralInfo;
use crate::infrastructure::windows::file_properties::PropertiesTarget;
use eframe::egui;
use rust_i18n::t;
use std::path::{Path, PathBuf};

const ICON_SIZE: f32 = 32.0;

pub fn show(ui: &mut egui::Ui, model: &mut WindowModel, intents: &mut Vec<Intent>) {
    if let PropertiesTarget::Drive(_) = model.target {
        return super::drive::show(ui, model, intents);
    }
    let infos = match &model.general {
        Load::Ready(infos) => infos.clone(),
        Load::Failed(error) => return widgets::error(ui, error),
        Load::Idle | Load::Loading => return widgets::loading(ui),
    };
    match model.target.clone() {
        PropertiesTarget::Multi(paths) => {
            let folders = infos.iter().filter(|info| info.is_dir).count() as u64;
            let label = contents_text(infos.len() as u64 - folders, folders);
            name_row(ui, model, Some(&label));
            separator(ui);
            selection(ui, model, &infos, &paths);
        }
        _ => {
            name_row(ui, model, None);
            separator(ui);
            if let Some(info) = infos.first() {
                item(ui, model, info);
            }
        }
    }
    separator(ui);
    attributes(ui, model, &infos);
    if infos.iter().any(|info| !info.is_dir && info.blocked) {
        separator(ui);
        grid(ui, "properties_unblock", |ui| {
            ui.label(t!("properties.security_label"));
            ui.vertical(|ui| {
                ui.add(egui::Label::new(t!("properties.blocked_hint")).wrap());
                ui.add_enabled(
                    !model.applying,
                    egui::Checkbox::new(&mut model.edits.unblock, t!("properties.unblock")),
                );
            });
            ui.end_row();
        });
    }
}

/// Icon and name box; a multi-selection shows its counts in a read-only box.
pub fn name_row(ui: &mut egui::Ui, model: &mut WindowModel, fixed: Option<&str>) {
    let texture = super::icon::texture(ui.ctx(), model);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(widgets::LABEL_WIDTH, ICON_SIZE),
            egui::Sense::hover(),
        );
        if let Some(texture) = &texture {
            let icon = egui::Rect::from_min_size(
                rect.left_center() - egui::vec2(0.0, ICON_SIZE / 2.0),
                egui::vec2(ICON_SIZE, ICON_SIZE),
            );
            egui::Image::new(texture).paint_at(ui, icon);
        }
        ui.add_space(10.0);
        match fixed {
            Some(text) => {
                let mut text = text.to_string();
                ui.add_enabled(
                    false,
                    egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY),
                );
            }
            None => {
                ui.add_enabled(
                    !model.applying,
                    egui::TextEdit::singleline(&mut model.edits.name).desired_width(f32::INFINITY),
                );
            }
        }
    });
}

fn item(ui: &mut egui::Ui, model: &WindowModel, info: &GeneralInfo) {
    grid(ui, "properties_type", |ui| {
        let label = if info.is_dir {
            t!("properties.type")
        } else {
            t!("properties.type_of_file")
        };
        row(ui, &label, &type_text(info));
        if let Some(program) = &info.default_program {
            row(ui, &t!("properties.opens_with"), program);
        }
    });
    separator(ui);
    grid(ui, "properties_size", |ui| {
        row(ui, &t!("properties.location"), &info.location);
        if info.is_dir {
            folder_size(ui, model);
        } else {
            row(ui, &t!("properties.size"), &size_text(info.size));
            if let Some(on_disk) = info.allocated {
                row(ui, &t!("properties.size_on_disk"), &size_text(on_disk));
            }
        }
    });
    separator(ui);
    grid(ui, "properties_dates", |ui| {
        row(ui, &t!("properties.created"), &date_text(info.created));
        if !info.is_dir {
            row(ui, &t!("properties.modified"), &date_text(info.modified));
            row(ui, &t!("properties.accessed"), &date_text(info.accessed));
        }
    });
}

fn type_text(info: &GeneralInfo) -> String {
    let extension = Path::new(&info.name)
        .extension()
        .filter(|_| !info.is_dir)
        .map(|extension| extension.to_string_lossy().to_lowercase());
    match extension {
        Some(extension) if !info.type_name.is_empty() => {
            format!("{} (.{extension})", info.type_name)
        }
        _ => info.type_name.clone(),
    }
}

/// Folder size and contents rows; "Calculating…" while the totals load.
fn folder_size(ui: &mut egui::Ui, model: &WindowModel) {
    let calculating = t!("file_info.calculating").to_string();
    match &model.totals {
        Load::Ready(totals) => {
            row(ui, &t!("properties.size"), &size_text(totals.size));
            row(
                ui,
                &t!("properties.contents"),
                &contents_text(totals.files, totals.folders),
            );
        }
        Load::Loading => {
            row(ui, &t!("properties.size"), &calculating);
            row(ui, &t!("properties.contents"), &calculating);
        }
        Load::Idle | Load::Failed(_) => {
            row(ui, &t!("properties.size"), &t!("file_info.unavailable"));
        }
    }
}

fn selection(ui: &mut egui::Ui, model: &WindowModel, infos: &[GeneralInfo], paths: &[PathBuf]) {
    grid(ui, "properties_selection", |ui| {
        row(ui, &t!("properties.type"), &multi_type(infos));
        row(ui, &t!("properties.location"), &multi_location(paths));
        if infos.iter().any(|info| info.is_dir) {
            folder_size(ui, model);
        } else {
            let total: u64 = infos.iter().map(|info| info.size).sum();
            let on_disk: u64 = infos.iter().filter_map(|info| info.allocated).sum();
            row(ui, &t!("properties.size"), &size_text(total));
            row(ui, &t!("properties.size_on_disk"), &size_text(on_disk));
        }
    });
}

fn multi_type(infos: &[GeneralInfo]) -> String {
    if infos.iter().all(|info| info.is_dir) {
        return t!("properties.all_folders").to_string();
    }
    let extension = |info: &GeneralInfo| {
        (!info.is_dir).then(|| {
            Path::new(&info.name)
                .extension()
                .map(|extension| extension.to_string_lossy().to_lowercase())
        })
    };
    match infos.first().and_then(extension) {
        Some(Some(ext))
            if infos
                .iter()
                .all(|info| extension(info) == Some(Some(ext.clone()))) =>
        {
            t!("properties.all_of_type", ext = ext).to_string()
        }
        _ => t!("properties.multiple_types").to_string(),
    }
}

fn multi_location(paths: &[PathBuf]) -> String {
    let mut parents = paths.iter().map(|path| path.parent());
    match parents.next().flatten() {
        Some(parent) if parents.all(|other| other == Some(parent)) => {
            t!("properties.all_in", folder = parent.to_string_lossy()).to_string()
        }
        _ => t!("properties.various_folders").to_string(),
    }
}

fn attributes(ui: &mut egui::Ui, model: &mut WindowModel, infos: &[GeneralInfo]) {
    let folders_only = infos.iter().all(|info| info.is_dir);
    grid(ui, "properties_attributes", |ui| {
        ui.label(t!("properties.attributes"));
        ui.add_enabled_ui(!model.applying, |ui| {
            ui.horizontal_wrapped(|ui| {
                let read_only = if folders_only {
                    t!("properties.read_only_folder")
                } else {
                    t!("properties.read_only")
                };
                widgets::tri_checkbox(ui, &mut model.edits.attributes.read_only, &read_only);
                widgets::tri_checkbox(
                    ui,
                    &mut model.edits.attributes.hidden,
                    &t!("properties.hidden"),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::button(ui, &t!("properties.advanced"), true) {
                        model.dialog = Some(Dialog::Advanced(model.edits.attributes));
                    }
                });
            });
        });
        ui.end_row();
    });
}
