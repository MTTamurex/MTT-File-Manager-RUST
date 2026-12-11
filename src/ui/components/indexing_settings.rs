//! Settings page that turns MTT indexing on or off per drive.

use eframe::egui;
use mtt_search_protocol::{IndexingDriveSelection, VolumeStatus};
use rust_i18n::t;

use crate::app::indexing_settings_state::SharedIndexingSaveState;
use crate::app::ImageViewerApp;
use crate::infrastructure::folder_size_policy::{self, FolderSizeDrives};
use crate::infrastructure::indexing_drives;
use crate::infrastructure::user_session_search::SessionVolumeStatus;
use crate::infrastructure::windows::DriveType;
use crate::ui::components::settings_ui::{self, Group, SettingRow, SettingsIcon};

struct DriveRow {
    letter: char,
    label: String,
    file_system: String,
}

/// What each indexer reports per drive: the search service, and this app for
/// drives the service cannot see (for example encrypted virtual drives).
struct IndexStatuses<'a> {
    service: &'a [VolumeStatus],
    session: &'a [SessionVolumeStatus],
}

/// A change made on the page this frame, applied once rendering is done.
enum Change {
    Indexing(IndexingDriveSelection),
    FolderSizes(FolderSizeDrives),
}

pub fn render_indexing_settings_section(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    settings_ui::section_header(
        ui,
        &t!("settings.indexing"),
        &t!("settings.indexing_description"),
    );
    let save_state = app.global_search.indexing_save.clone();
    let (pending, error) = {
        let state = save_state.lock();
        (state.pending, state.error.clone())
    };
    let can_change = app.global_search.available && indexing_drives::is_known() && !pending;
    if !app.global_search.available || !indexing_drives::is_known() {
        settings_ui::warning_hint(ui, &t!("settings.indexing_service_unavailable"));
    }
    if pending {
        settings_ui::hint(ui, &t!("settings.indexing_saving"));
    }
    if let Some(error) = error {
        settings_ui::warning_hint(ui, &t!("settings.indexing_save_failed", error = error));
    }
    ui.add_space(settings_ui::SPACE_MD);

    let selection = indexing_drives::selection();
    let folder_sizes = folder_size_policy::current();
    let mut change = None;
    Group::new(&t!("settings.group_all_drives"))
        .description(&t!("settings.indexing_effects"))
        .show(ui, |card| {
            render_all_drives(card, selection, folder_sizes, can_change, &mut change);
        });

    let drives = local_drives(app);
    let statuses = IndexStatuses {
        service: &app.global_search.status_volumes,
        session: &app.global_search.session_status_volumes,
    };
    Group::new(&t!("settings.group_drives")).show(ui, |card| {
        if drives.is_empty() {
            card.row(|ui| {
                SettingRow::new(&t!("settings.indexing_no_drives"))
                    .icon(SettingsIcon::Drive)
                    .stacked(ui, |_| ())
            });
        }
        for drive in &drives {
            card.row(|ui| {
                render_drive(
                    ui,
                    drive,
                    (selection, folder_sizes),
                    &statuses,
                    can_change,
                    &mut change,
                )
            });
        }
    });

    match change {
        Some(Change::Indexing(selection)) => request_change(ui.ctx(), selection, &save_state),
        Some(Change::FolderSizes(drives)) => {
            folder_size_policy::set(drives);
            app.save_folder_size_policy_preference();
        }
        None => {}
    }
}

/// Switches for every drive at once, drives attached later included.
fn render_all_drives(
    card: &mut settings_ui::Card,
    selection: IndexingDriveSelection,
    folder_sizes: FolderSizeDrives,
    can_change: bool,
    change: &mut Option<Change>,
) {
    let mut all_indexed = selection.all_enabled();
    let toggled = card.row(|ui| {
        let title = t!("settings.indexing_all_drives");
        SettingRow::new(&title)
            .icon(SettingsIcon::Database)
            .description(&t!("settings.indexing_all_drives_description"))
            .show(ui, |ui| {
                ui.add_enabled_ui(can_change, |ui| {
                    settings_ui::toggle_switch(ui, &mut all_indexed, &title).changed()
                })
                .inner
            })
    });
    if toggled {
        *change = Some(Change::Indexing(IndexingDriveSelection::all(all_indexed)));
    }
    let mut all_sizes = folder_sizes.all_on();
    let toggled = card.row(|ui| {
        SettingRow::new(&t!("settings.indexing_all_folder_sizes"))
            .icon(SettingsIcon::Folders)
            .description(&t!("settings.indexing_folder_sizes_description"))
            .toggle(ui, &mut all_sizes)
    });
    if toggled {
        *change = Some(Change::FolderSizes(FolderSizeDrives::all(all_sizes)));
    }
}

fn render_drive(
    ui: &mut egui::Ui,
    drive: &DriveRow,
    (selection, folder_sizes): (IndexingDriveSelection, FolderSizeDrives),
    statuses: &IndexStatuses<'_>,
    can_change: bool,
    change: &mut Option<Change>,
) {
    let disabled = indexing_drives::is_disabled(drive.letter);
    let mut enabled = !disabled;
    let title = drive_title(drive);
    let status = drive_status(drive.letter, disabled, statuses);
    let (toggled, sizes_toggled) = SettingRow::new(&title)
        .icon(SettingsIcon::Drive)
        .description(&status)
        .show_with_body(
            ui,
            |ui| {
                ui.add_enabled_ui(can_change, |ui| {
                    settings_ui::toggle_switch(ui, &mut enabled, &title).changed()
                })
                .inner
            },
            |ui| {
                if !disabled {
                    return None;
                }
                let mut sizes = folder_sizes.is_on(drive.letter);
                settings_ui::toggle_row(ui, &t!("settings.indexing_drive_folder_sizes"), &mut sizes)
                    .then_some(sizes)
            },
        );
    if toggled {
        *change = Some(Change::Indexing(
            selection.with_drive(drive.letter, enabled),
        ));
    }
    if let Some(sizes) = sizes_toggled {
        *change = Some(Change::FolderSizes(
            folder_sizes.with_drive(drive.letter, sizes),
        ));
    }
}

fn drive_title(drive: &DriveRow) -> String {
    let letter = format!("{}:", drive.letter);
    // Shell display names already end with the letter, as in "Name (X:)".
    let mut title = if drive.label.is_empty() {
        letter
    } else if drive.label.contains(&letter) {
        drive.label.clone()
    } else {
        format!("{letter} {}", drive.label)
    };
    if !drive.file_system.is_empty() {
        title.push_str(&format!(" ({})", drive.file_system));
    }
    title
}

fn drive_status(letter: char, disabled: bool, statuses: &IndexStatuses<'_>) -> String {
    if disabled {
        return t!("settings.indexing_status_off").to_string();
    }
    if let Some(volume) = statuses
        .session
        .iter()
        .find(|volume| volume.drive_letter.eq_ignore_ascii_case(&letter))
    {
        return if volume.failed {
            t!("settings.indexing_status_error").to_string()
        } else if volume.scanning {
            t!("settings.indexing_status_scanning").to_string()
        } else {
            t!(
                "settings.indexing_status_ready",
                count = volume.files_indexed
            )
            .to_string()
        };
    }
    match statuses
        .service
        .iter()
        .find(|volume| volume.drive_letter.eq_ignore_ascii_case(&letter))
    {
        Some(volume) if volume.state == "ready" => t!(
            "settings.indexing_status_ready",
            count = volume.files_indexed
        )
        .to_string(),
        Some(volume) if volume.state == "error" => t!("settings.indexing_status_error").to_string(),
        Some(_) => t!("settings.indexing_status_scanning").to_string(),
        None => t!("settings.indexing_status_waiting").to_string(),
    }
}

/// Drives the service may index: every local drive except network and
/// optical drives, as the service's own discovery does.
fn local_drives(app: &ImageViewerApp) -> Vec<DriveRow> {
    let mut drives: Vec<DriveRow> = app
        .drive_state
        .disks
        .iter()
        .filter_map(|(path, label)| {
            let letter =
                crate::infrastructure::windows::extract_drive_letter(std::path::Path::new(path))?;
            let info = app.drive_state.cached_drive_info(path);
            if info
                .as_ref()
                .is_some_and(|info| matches!(info.drive_type, DriveType::Remote | DriveType::Cdrom))
            {
                return None;
            }
            Some(DriveRow {
                letter,
                label: label.clone(),
                file_system: info.map(|info| info.file_system).unwrap_or_default(),
            })
        })
        .collect();
    drives.sort_by_key(|drive| drive.letter);
    drives.dedup_by_key(|drive| drive.letter);
    drives
}

/// Sends the new selection to the service off the UI thread.
fn request_change(
    ctx: &egui::Context,
    selection: IndexingDriveSelection,
    save_state: &SharedIndexingSaveState,
) {
    {
        let mut state = save_state.lock();
        state.pending = true;
        state.error = None;
    }
    let thread_state = save_state.clone();
    let thread_ctx = ctx.clone();
    let spawned = std::thread::Builder::new()
        .name("indexing-drives-save".into())
        .spawn(move || {
            let result = indexing_drives::save_to_service(selection);
            let mut state = thread_state.lock();
            state.pending = false;
            if let Err(error) = result {
                log::warn!("[INDEXING] Changing indexed drives failed: {error}");
                state.error = Some(error);
            }
            thread_ctx.request_repaint();
        });
    if let Err(error) = spawned {
        let mut state = save_state.lock();
        state.pending = false;
        state.error = Some(error.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(label: &str) -> DriveRow {
        DriveRow {
            letter: 'X',
            label: label.to_string(),
            file_system: "cryptoFs".to_string(),
        }
    }

    #[test]
    fn title_does_not_repeat_the_letter_of_shell_display_names() {
        assert_eq!(drive_title(&row("Vault (X:)")), "Vault (X:) (cryptoFs)");
        assert_eq!(drive_title(&row("Vault")), "X: Vault (cryptoFs)");
        assert_eq!(drive_title(&row("")), "X: (cryptoFs)");
    }

    #[test]
    fn drives_indexed_by_the_app_show_their_own_status() {
        let session = [
            SessionVolumeStatus {
                drive_letter: 'X',
                files_indexed: 7,
                scanning: false,
                failed: false,
            },
            SessionVolumeStatus {
                drive_letter: 'Y',
                files_indexed: 0,
                scanning: true,
                failed: false,
            },
            SessionVolumeStatus {
                drive_letter: 'W',
                files_indexed: 0,
                scanning: false,
                failed: true,
            },
        ];
        let statuses = IndexStatuses {
            service: &[],
            session: &session,
        };
        assert_eq!(
            drive_status('X', false, &statuses),
            t!("settings.indexing_status_ready", count = 7).to_string()
        );
        assert_eq!(
            drive_status('Y', false, &statuses),
            t!("settings.indexing_status_scanning").to_string()
        );
        assert_eq!(
            drive_status('W', false, &statuses),
            t!("settings.indexing_status_error").to_string()
        );
        assert_eq!(
            drive_status('Z', false, &statuses),
            t!("settings.indexing_status_waiting").to_string()
        );
        assert_eq!(
            drive_status('X', true, &statuses),
            t!("settings.indexing_status_off").to_string()
        );
    }
}
