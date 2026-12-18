//! Body of a drive: Capacity, Drive health (from the SMART snapshot the app
//! already keeps) and Device facts. Sections without data are left out, so
//! network and removable drives show only what applies to them.

use super::capacity;
use super::section::{property_rows, title_row, Blocks};
use super::style::{self, field};
use super::summary::{tiles, Tile};
use crate::domain::file_entry::DriveInfo;
use crate::ui::components::settings_ui::SettingsIcon;
use eframe::egui;
use mtt_search_protocol::{DriveHealthSnapshot, DriveHealthState, DriveRotation};
use rust_i18n::t;

type Rows = Vec<(String, String)>;

fn push(rows: &mut Rows, key: &str, value: Option<String>) {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        rows.push((field(t!(key)), value));
    }
}

pub(crate) fn render(ui: &mut egui::Ui, blocks: &mut Blocks, drive: &DriveInfo) {
    blocks.start(ui);
    title_row(
        ui,
        SettingsIcon::Database,
        &t!("inspector.section_capacity"),
    );
    let used = drive.total_space.saturating_sub(drive.free_space);
    capacity::render(ui, used, drive.total_space, Some(drive.free_space));

    if let Some(snapshot) = drive.health.as_ref() {
        health_section(ui, blocks, snapshot);
    }
    blocks.rows(
        ui,
        SettingsIcon::Drive,
        &t!("inspector.section_device"),
        &device_rows(drive),
    );
}

fn health_section(ui: &mut egui::Ui, blocks: &mut Blocks, snapshot: &DriveHealthSnapshot) {
    let colors = style::colors(ui.ctx());
    let mut items = Vec::new();
    if snapshot.smart_available {
        let (icon, color) = match snapshot.health_state {
            DriveHealthState::Good => (SettingsIcon::CheckCircle, colors.success),
            DriveHealthState::Warning => (SettingsIcon::Warning, colors.warning),
            DriveHealthState::Critical => (SettingsIcon::Warning, colors.error),
            DriveHealthState::Unknown => (SettingsIcon::Info, colors.secondary),
        };
        items.push(
            Tile::new(
                health_text(&snapshot.health_state),
                t!("inspector.health").to_string(),
            )
            .with_icon(icon, color),
        );
    }
    if let Some(temperature) = snapshot.temperature_celsius {
        items.push(Tile::new(
            format!("{temperature} °C"),
            t!("inspector.temperature").to_string(),
        ));
    }
    let rows = health_rows(snapshot);
    if items.is_empty() && rows.is_empty() {
        return;
    }
    blocks.start(ui);
    title_row(ui, SettingsIcon::Activity, &t!("inspector.section_health"));
    tiles(ui, &items, 2);
    if !items.is_empty() && !rows.is_empty() {
        ui.add_space(style::TITLE_GAP);
    }
    property_rows(ui, &rows);
}

fn health_rows(snapshot: &DriveHealthSnapshot) -> Rows {
    let mut rows = Rows::new();
    push(
        &mut rows,
        "file_info.drive_power_cycles",
        snapshot.power_cycle_count.map(|count| count.to_string()),
    );
    push(
        &mut rows,
        "file_info.drive_power_on_hours",
        snapshot
            .power_on_hours
            .map(|hours| format!("{} {}", hours, t!("file_info.hours_unit"))),
    );
    push(
        &mut rows,
        "file_info.drive_total_reads",
        snapshot.total_host_reads_bytes.map(format_u128_size),
    );
    push(
        &mut rows,
        "file_info.drive_total_writes",
        snapshot.total_host_writes_bytes.map(format_u128_size),
    );
    rows
}

/// Technical facts; the model is already in the header.
fn device_rows(drive: &DriveInfo) -> Rows {
    let mut rows = Rows::new();
    push(
        &mut rows,
        "file_info.type",
        Some(format!("{:?}", drive.drive_type)),
    );
    let file_system = if drive.file_system.is_empty() {
        t!("file_info.unknown_date").to_string()
    } else {
        drive.file_system.clone()
    };
    push(&mut rows, "file_info.filesystem", Some(file_system));
    let snapshot = drive.health.as_ref();
    push(
        &mut rows,
        "file_info.drive_letter",
        snapshot.map(|s| format!("{}:", s.drive_letter.to_ascii_uppercase())),
    );
    push(
        &mut rows,
        "file_info.drive_serial",
        drive.serial_number.clone(),
    );
    push(
        &mut rows,
        "file_info.drive_firmware",
        drive.firmware_revision.clone(),
    );
    push(
        &mut rows,
        "file_info.drive_bus_type",
        drive.bus_type.clone(),
    );
    let Some(snapshot) = snapshot else {
        return rows;
    };
    push(
        &mut rows,
        "file_info.drive_transfer_mode",
        transfer_mode(snapshot),
    );
    push(
        &mut rows,
        "file_info.drive_standard",
        snapshot.standard.clone(),
    );
    push(
        &mut rows,
        "file_info.drive_rotation",
        match snapshot.rotation {
            DriveRotation::Unknown => None,
            DriveRotation::SolidState => Some(t!("file_info.drive_solid_state").to_string()),
            DriveRotation::Rpm(rpm) => Some(format!("{rpm} RPM")),
        },
    );
    if !snapshot.features.is_empty() {
        push(
            &mut rows,
            "file_info.drive_features",
            Some(snapshot.features.join(", ")),
        );
    }
    rows
}

fn transfer_mode(snapshot: &DriveHealthSnapshot) -> Option<String> {
    match (
        snapshot.current_transfer_mode.as_deref(),
        snapshot.max_transfer_mode.as_deref(),
    ) {
        (Some(current), Some(maximum)) => Some(format!("{current} | {maximum}")),
        (Some(value), None) | (None, Some(value)) if !value.is_empty() => Some(value.to_string()),
        _ => None,
    }
}

fn health_text(state: &DriveHealthState) -> String {
    match state {
        DriveHealthState::Good => t!("file_info.health_good"),
        DriveHealthState::Warning => t!("file_info.health_warning"),
        DriveHealthState::Critical => t!("file_info.health_critical"),
        DriveHealthState::Unknown => t!("file_info.health_unknown"),
    }
    .to_string()
}

fn format_u128_size(bytes: u128) -> String {
    const UNITS: [&str; 7] = ["bytes", "KB", "MB", "GB", "TB", "PB", "EB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", UNITS[unit])
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::format_u128_size;

    #[test]
    fn formats_large_drive_counters_without_u64_truncation() {
        assert_eq!(format_u128_size(1024u128.pow(5)), "1.00 PB");
        assert_eq!(format_u128_size(512), "512 bytes");
    }
}
