//! Security tab, as Windows arranges it. Read only: Edit… and Advanced open
//! Windows' own Security page and press its button of the same name.
use super::widgets::{self, grid, row};
use super::window::Intent;
use crate::app::properties::model::{Load, WindowModel};
use crate::infrastructure::windows::file_properties::security::sheet::SheetButton;
use crate::infrastructure::windows::file_properties::security::{Access, Permission};
use crate::infrastructure::windows::file_properties::PropertiesTarget;
use eframe::egui;
use rust_i18n::t;
use std::sync::OnceLock;

pub fn show(ui: &mut egui::Ui, model: &mut WindowModel, intents: &mut Vec<Intent>) {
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
    let accounts = match &info.access {
        Access::Listed(accounts) => accounts,
        Access::Unrestricted => {
            widgets::secondary(ui, &t!("properties.null_dacl"));
            return;
        }
    };
    ui.label(t!("properties.principals"));
    let selected_id = ui.id().with("properties_security_selected");
    let mut selected: usize = ui.data(|data| data.get_temp(selected_id)).unwrap_or(0);
    selected = selected.min(accounts.len().saturating_sub(1));
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::ScrollArea::vertical()
            .id_salt("properties_principals")
            .max_height(110.0)
            .show(ui, |ui| {
                for (index, entry) in accounts.iter().enumerate() {
                    let response = ui.add_sized(
                        [ui.available_width(), 20.0],
                        egui::Button::selectable(index == selected, &entry.account),
                    );
                    if response.clicked() {
                        selected = index;
                    }
                }
            });
    });
    ui.data_mut(|data| data.insert_temp(selected_id, selected));
    ui.add_space(6.0);
    // One dialog at a time: it is modal to this window.
    let can_edit = !model.editing_security;
    let mut open = None;
    ui.horizontal(|ui| {
        ui.label(t!("properties.edit_hint"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Windows' shield when changing them asks for administrator rights.
            let shield = (!info.can_change).then(|| shield(ui.ctx())).flatten();
            let edit = match &shield {
                Some(shield) => egui::Button::image_and_text(
                    egui::Image::new(shield).fit_to_exact_size(egui::vec2(16.0, 16.0)),
                    t!("properties.edit"),
                ),
                None => egui::Button::new(t!("properties.edit")),
            };
            if ui
                .add_enabled(can_edit, edit.min_size(widgets::BUTTON_SIZE))
                .clicked()
            {
                open = Some(SheetButton::Edit);
            }
        });
    });
    let Some(entry) = accounts.get(selected) else {
        intents.extend(open.map(Intent::EditSecurity));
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
                let name = entry.account.split(" (").next().unwrap_or(&entry.account);
                ui.label(t!("properties.permissions_for", name = name));
                ui.label(t!("properties.allow"));
                ui.label(t!("properties.deny"));
                ui.end_row();
                for permission in Permission::ROWS {
                    if permission == Permission::ListFolderContents && !is_dir {
                        continue;
                    }
                    ui.label(row_label(permission));
                    ui.label(mark(entry.allowed.has(permission)));
                    ui.label(mark(entry.denied.has(permission)));
                    ui.end_row();
                }
            });
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add(egui::Label::new(t!("properties.advanced_hint")).wrap());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::button(ui, &t!("properties.advanced_security"), can_edit) {
                open = Some(SheetButton::Advanced);
            }
        });
    });
    intents.extend(open.map(Intent::EditSecurity));
}

fn mark(on: bool) -> &'static str {
    if on {
        "✔"
    } else {
        ""
    }
}

fn row_label(permission: Permission) -> String {
    match permission {
        Permission::FullControl => t!("properties.right_full"),
        Permission::Modify => t!("properties.right_modify"),
        Permission::ReadAndExecute => t!("properties.right_read_execute"),
        Permission::ListFolderContents => t!("properties.right_list"),
        Permission::Read => t!("properties.right_read"),
        Permission::Write => t!("properties.right_write"),
        Permission::Special => t!("properties.right_special"),
    }
    .to_string()
}

/// Windows' shield icon, read once and kept as a texture.
fn shield(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    static PIXELS: OnceLock<Option<(Vec<u8>, u32, u32)>> = OnceLock::new();
    let id = egui::Id::new("properties_shield");
    if let Some(texture) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(id)) {
        return Some(texture);
    }
    let (rgba, width, height) = PIXELS
        .get_or_init(|| crate::infrastructure::windows::icons::extract_shield_icon().ok())
        .as_ref()?;
    let image = egui::ColorImage::from_rgba_unmultiplied([*width as usize, *height as usize], rgba);
    let texture = ctx.load_texture("properties_shield", image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
    Some(texture)
}
