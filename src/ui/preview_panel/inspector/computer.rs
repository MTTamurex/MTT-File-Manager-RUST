//! Body of This PC: storage of the fixed drives and the system information
//! already collected at startup, in Storage, Hardware, Operating system and
//! BIOS sections.

use super::capacity;
use super::section::{title_row, Blocks};
use super::style::field;
use super::summary::note;
use crate::infrastructure::windows::{format_bios_date, format_size, SystemSpec};
use crate::ui::components::settings_ui::SettingsIcon;
use eframe::egui;
use rust_i18n::t;

type Rows = Vec<(String, String)>;

fn push(rows: &mut Rows, label: String, value: &str) {
    if !value.is_empty() {
        rows.push((label, value.to_string()));
    }
}

fn hardware_rows(spec: &SystemSpec) -> Rows {
    let mut rows = Rows::new();
    push(
        &mut rows,
        field(t!("file_info.processor")),
        &spec.cpu_display(),
    );
    if spec.total_ram_bytes > 0 {
        rows.push((
            field(t!("file_info.installed_ram")),
            format_size(spec.total_ram_bytes),
        ));
    }
    if let Some(gpu) = spec.gpu_display() {
        push(&mut rows, field(t!("file_info.graphics_card")), &gpu);
    }
    push(
        &mut rows,
        t!("inspector.motherboard").to_string(),
        &spec.board_product,
    );
    push(
        &mut rows,
        field(t!("file_info.board_manufacturer")),
        &spec.board_manufacturer,
    );
    rows
}

fn os_rows(spec: &SystemSpec) -> Rows {
    let mut rows = Rows::new();
    push(
        &mut rows,
        field(t!("file_info.os_edition")),
        &spec.os_edition,
    );
    push(
        &mut rows,
        field(t!("file_info.os_version")),
        &spec.os_version,
    );
    push(&mut rows, field(t!("file_info.os_build")), &spec.os_build);
    rows
}

fn bios_rows(spec: &SystemSpec) -> Rows {
    let mut rows = Rows::new();
    push(
        &mut rows,
        t!("inspector.bios_brand").to_string(),
        &spec.bios_vendor,
    );
    push(
        &mut rows,
        field(t!("file_info.os_version")),
        &spec.bios_version,
    );
    if !spec.bios_release_date.is_empty() {
        rows.push((
            t!("inspector.bios_date").to_string(),
            format_bios_date(&spec.bios_release_date),
        ));
    }
    if let Some(uefi) = spec.firmware_is_uefi {
        let mode = if uefi {
            t!("file_info.bios_mode_uefi")
        } else {
            t!("file_info.bios_mode_legacy")
        };
        rows.push((t!("inspector.bios_mode").to_string(), mode.to_string()));
    }
    rows
}

/// `storage`: used and total bytes of the fixed drives, once refreshed.
pub(crate) fn render(
    ui: &mut egui::Ui,
    blocks: &mut Blocks,
    spec: &SystemSpec,
    storage: Option<(u64, u64)>,
) {
    blocks.start(ui);
    title_row(ui, SettingsIcon::Database, &t!("inspector.section_storage"));
    match storage {
        Some((used, total)) => capacity::render(ui, used, total, None),
        None => note(ui, &t!("file_info.calculating")),
    }

    blocks.rows(
        ui,
        SettingsIcon::Cpu,
        &t!("inspector.section_hardware"),
        &hardware_rows(spec),
    );
    blocks.rows(
        ui,
        SettingsIcon::Display,
        &t!("inspector.section_os"),
        &os_rows(spec),
    );
    blocks.rows(
        ui,
        SettingsIcon::Settings,
        &t!("inspector.section_bios"),
        &bios_rows(spec),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_system_facts_are_left_out() {
        let spec = SystemSpec::default();
        assert!(os_rows(&spec).is_empty());
        assert!(bios_rows(&spec).is_empty());
    }
}
