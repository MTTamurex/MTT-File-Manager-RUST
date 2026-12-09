//! Security tab, as Windows arranges it. Read only: Edit… and Advanced open
//! the Windows sheet, where permissions are changed.
use super::widgets::{self, grid, row};
use crate::app::properties::model::{Load, Request, WindowModel};
use crate::infrastructure::windows::file_properties::security::Rights;
use crate::infrastructure::windows::file_properties::PropertiesTarget;
use eframe::egui;
use rust_i18n::t;

pub fn show(ui: &mut egui::Ui, model: &mut WindowModel) {
    let info = match &model.security {
        Load::Ready(info) => info.clone(),
        Load::Failed(error) => return widgets::error(ui, error),
        Load::Idle | Load::Loading => return widgets::loading(ui),
    };
    let object = model
        .target
        .paths()
        .first()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    grid(ui, "properties_security_object", |ui| {
        row(ui, &t!("properties.object_name"), &object);
        row(
            ui,
            &t!("properties.owner"),
            info.owner.as_deref().unwrap_or("—"),
        );
    });
    ui.add_space(10.0);
    if info.null_dacl {
        widgets::secondary(ui, &t!("properties.null_dacl"));
        return;
    }
    ui.label(t!("properties.principals"));
    let selected_id = ui.id().with("properties_security_selected");
    let mut selected: usize = ui.data(|data| data.get_temp(selected_id)).unwrap_or(0);
    selected = selected.min(info.entries.len().saturating_sub(1));
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::ScrollArea::vertical()
            .id_salt("properties_principals")
            .max_height(110.0)
            .show(ui, |ui| {
                for (index, entry) in info.entries.iter().enumerate() {
                    let response = ui.add_sized(
                        [ui.available_width(), 20.0],
                        egui::Button::selectable(index == selected, &entry.principal),
                    );
                    if response.clicked() {
                        selected = index;
                    }
                }
            });
    });
    ui.data_mut(|data| data.insert_temp(selected_id, selected));
    ui.add_space(6.0);
    let mut open_windows_sheet = false;
    ui.horizontal(|ui| {
        ui.label(t!("properties.edit_hint"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            open_windows_sheet |= widgets::button(ui, &t!("properties.edit"), true);
        });
    });
    let Some(entry) = info.entries.get(selected) else {
        return;
    };
    ui.add_space(8.0);
    let is_dir = !matches!(model.target, PropertiesTarget::File(_));
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::Grid::new("properties_rights")
            .num_columns(3)
            .spacing([24.0, 6.0])
            .striped(true)
            .show(ui, |ui| {
                let name = entry
                    .principal
                    .split(" (")
                    .next()
                    .unwrap_or(&entry.principal);
                ui.label(t!("properties.permissions_for", name = name));
                ui.label(t!("properties.allow"));
                ui.label(t!("properties.deny"));
                ui.end_row();
                for (label, allow, deny) in rights_rows(&entry.allow, &entry.deny, is_dir) {
                    ui.label(label);
                    ui.label(mark(allow));
                    ui.label(mark(deny));
                    ui.end_row();
                }
            });
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add(egui::Label::new(t!("properties.advanced_hint")).wrap());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            open_windows_sheet |= widgets::button(ui, &t!("properties.advanced_security"), true);
        });
    });
    if open_windows_sheet {
        model
            .requests
            .push(Request::WindowsSheet(model.target.paths()));
    }
}

fn mark(on: bool) -> &'static str {
    if on {
        "✔"
    } else {
        ""
    }
}

fn rights_rows(allow: &Rights, deny: &Rights, is_dir: bool) -> Vec<(String, bool, bool)> {
    let mut rows = vec![
        (
            t!("properties.right_full").to_string(),
            allow.full_control,
            deny.full_control,
        ),
        (
            t!("properties.right_modify").to_string(),
            allow.modify,
            deny.modify,
        ),
        (
            t!("properties.right_read_execute").to_string(),
            allow.read_execute,
            deny.read_execute,
        ),
    ];
    if is_dir {
        rows.push((
            t!("properties.right_list").to_string(),
            allow.list_folder,
            deny.list_folder,
        ));
    }
    rows.extend([
        (
            t!("properties.right_read").to_string(),
            allow.read,
            deny.read,
        ),
        (
            t!("properties.right_write").to_string(),
            allow.write,
            deny.write,
        ),
        (
            t!("properties.right_special").to_string(),
            allow.special,
            deny.special,
        ),
    ]);
    rows
}
