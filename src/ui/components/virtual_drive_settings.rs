//! Virtual drive settings modal for configuring SSD/HDD optimization

use crate::infrastructure::io_priority;
use crate::infrastructure::virtual_drive_config::{
    detect_virtual_drives as detect_virtual_drives_from_system, get_all_overrides,
    remove_drive_override, set_drive_override, DiskTypeOverride,
};
use crate::ui::components::settings_ui::{self, Group, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Drive detection probes every volume, so the list is reused across frames
/// and refreshed at this interval or right after a change.
const REDETECT_INTERVAL: Duration = Duration::from_secs(5);

/// Info about a detected virtual drive
#[derive(Clone)]
struct VirtualDriveInfo {
    letter: char,
    label: String,
    file_system: String,
    current_override: Option<DiskTypeOverride>,
    /// Disk type detected behind the vault (`Some(true)` = SSD).
    auto_is_ssd: Option<bool>,
}

#[derive(Clone)]
struct DetectedDrives {
    drives: Arc<Vec<VirtualDriveInfo>>,
    detected_at: Instant,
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

    let virtual_drives = cached_virtual_drives(ui.ctx());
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
            for drive_info in virtual_drives.iter() {
                card.row(|ui| {
                    if render_drive_row(ui, drive_info) {
                        forget_virtual_drives(ui.ctx());
                    }
                });
            }
        });
}

fn detected_drives_id() -> egui::Id {
    egui::Id::new("virtual_drive_settings_detected")
}

fn cached_virtual_drives(ctx: &egui::Context) -> Arc<Vec<VirtualDriveInfo>> {
    let id = detected_drives_id();
    if let Some(cached) = ctx.data(|data| data.get_temp::<DetectedDrives>(id)) {
        if cached.detected_at.elapsed() < REDETECT_INTERVAL {
            return cached.drives;
        }
    }
    let drives = Arc::new(load_virtual_drives());
    ctx.data_mut(|data| {
        data.insert_temp(
            id,
            DetectedDrives {
                drives: drives.clone(),
                detected_at: Instant::now(),
            },
        )
    });
    drives
}

fn forget_virtual_drives(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<DetectedDrives>(detected_drives_id()));
}

/// Detect all virtual drives in the system
fn load_virtual_drives() -> Vec<VirtualDriveInfo> {
    let mut virtual_drives = Vec::new();
    let overrides = get_all_overrides();

    for drive in detect_virtual_drives_from_system() {
        let auto_is_ssd = io_priority::auto_detect_virtual_is_ssd(drive.letter, &drive.label);
        virtual_drives.push(VirtualDriveInfo {
            letter: drive.letter,
            label: drive.label,
            file_system: drive.file_system,
            current_override: overrides.get(&drive.letter).copied(),
            auto_is_ssd,
        });
    }

    virtual_drives
}

/// One drive: its optimization (SSD or HDD) and, when overridden, a reset.
/// Returns true when the configuration changed.
fn render_drive_row(ui: &mut egui::Ui, drive_info: &VirtualDriveInfo) -> bool {
    let mut changed = false;
    let title = if drive_info.label.is_empty() {
        format!("{}:\\", drive_info.letter)
    } else {
        format!("{}:\\ {}", drive_info.letter, drive_info.label)
    };
    let mut description = drive_info.file_system.clone();
    if drive_info.current_override.is_none() {
        let label = match drive_info.auto_is_ssd {
            Some(is_ssd) => t!(
                "vdrive_settings.auto_detected_label",
                kind = if is_ssd {
                    t!("vdrive_settings.ssd")
                } else {
                    t!("vdrive_settings.hdd")
                }
            ),
            None => t!("vdrive_settings.auto_unknown_label"),
        };
        description = format!("{description} {label}");
    }
    let auto_type = if drive_info.auto_is_ssd.unwrap_or(true) {
        DiskTypeOverride::SSD
    } else {
        DiskTypeOverride::HDD
    };
    let current_type = drive_info.current_override.unwrap_or(auto_type);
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
                    changed = true;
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
                    changed = true;
                }
            }
        });
    changed
}
