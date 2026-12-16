//! Virtual drive settings modal for configuring SSD/HDD optimization

use crate::infrastructure::io_priority;
use crate::infrastructure::virtual_drive_config::{
    detect_virtual_drives as detect_virtual_drives_from_system, get_all_overrides,
    remove_drive_override, set_drive_override, DiskTypeOverride,
};
use crate::ui::components::settings_ui::{self, Group, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

/// Info about a detected virtual drive
#[derive(Clone)]
struct VirtualDriveInfo {
    letter: char,
    label: String,
    file_system: String,
    current_override: Option<DiskTypeOverride>,
}

pub fn render_virtual_drive_settings_section(ui: &mut egui::Ui) {
    settings_ui::section_header(
        ui,
        &t!("settings.virtual_drives"),
        &t!("vdrive_settings.description"),
    );
    settings_ui::hint(ui, &t!("vdrive_settings.ssd_desc"));
    settings_ui::hint(ui, &t!("vdrive_settings.hdd_desc"));
    ui.add_space(settings_ui::SPACE_MD);

    let virtual_drives = load_virtual_drives();
    Group::new(&t!("settings.group_drives"))
        .description(&t!("vdrive_settings.config_info"))
        .show(ui, |card| {
            if virtual_drives.is_empty() {
                card.row(|ui| {
                    SettingRow::new(&t!("vdrive_settings.no_drives"))
                        .icon(SettingsIcon::Drive)
                        .description(&t!("vdrive_settings.typical_drives"))
                        .stacked(ui, |ui| {
                            for name in ["Cryptomator (CryptoFS)", "Dokan", "WinFsp"] {
                                settings_ui::hint(ui, &format!("• {name}"));
                            }
                        })
                });
            }
            for drive_info in &virtual_drives {
                card.row(|ui| render_drive_row(ui, drive_info));
            }
        });
}

/// Detect all virtual drives in the system
fn load_virtual_drives() -> Vec<VirtualDriveInfo> {
    let mut virtual_drives = Vec::new();
    let overrides = get_all_overrides();

    for drive in detect_virtual_drives_from_system() {
        virtual_drives.push(VirtualDriveInfo {
            letter: drive.letter,
            label: drive.label,
            file_system: drive.file_system,
            current_override: overrides.get(&drive.letter).copied(),
        });
    }

    virtual_drives
}

/// One drive: its optimization (SSD or HDD) and, when overridden, a reset.
fn render_drive_row(ui: &mut egui::Ui, drive_info: &VirtualDriveInfo) {
    let title = if drive_info.label.is_empty() {
        format!("{}:\\", drive_info.letter)
    } else {
        format!("{}:\\ {}", drive_info.letter, drive_info.label)
    };
    let mut description = drive_info.file_system.clone();
    if drive_info.current_override.is_none() {
        description = format!("{description} {}", t!("vdrive_settings.default_label"));
    }
    let current_type = drive_info.current_override.unwrap_or(DiskTypeOverride::SSD);
    let selected = usize::from(!matches!(current_type, DiskTypeOverride::SSD));
    SettingRow::new(&title)
        .icon(SettingsIcon::Drive)
        .description(description.trim())
        .show(ui, |ui| {
            ui.set_height(settings_ui::SEGMENTED_CHOICE_HEIGHT);
            if drive_info.current_override.is_some()
                && ui
                    .horizontal_centered(|ui| ui.button(t!("vdrive_settings.remove")))
                    .inner
                    .clicked()
            {
                if let Err(e) = remove_drive_override(drive_info.letter) {
                    log::error!("[Config] Failed to remove override: {}", e);
                } else {
                    io_priority::invalidate_drive_cache(drive_info.letter);
                }
            }
            let choice = settings_ui::segmented_choice(
                ui,
                &[&t!("vdrive_settings.ssd"), &t!("vdrive_settings.hdd")],
                selected,
            );
            if let Some(index) = choice {
                let target = if index == 0 {
                    DiskTypeOverride::SSD
                } else {
                    DiskTypeOverride::HDD
                };
                if let Err(e) = set_drive_override(drive_info.letter, target) {
                    log::error!("[Config] Failed to set {:?} override: {}", target, e);
                } else {
                    io_priority::invalidate_drive_cache(drive_info.letter);
                }
            }
        });
}
