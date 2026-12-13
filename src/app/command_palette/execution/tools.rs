//! Tool commands: folder tools, maintenance windows, network dialogs and updates.
use crate::app::command_palette::catalog::Command;
use crate::app::ImageViewerApp;
use crate::infrastructure::windows::terminal_launch;
use eframe::egui;
use std::path::Path;

// `ctx` is only needed to start update checks.
#[cfg_attr(not(feature = "online-updates"), allow(unused_variables))]
pub(super) fn execute(app: &mut ImageViewerApp, command: Command, ctx: &egui::Context) {
    match command {
        Command::OpenTerminal | Command::OpenTerminalAdmin => {
            let folder =
                app.resolve_network_location_path(Path::new(&app.navigation_state.current_path));
            if command == Command::OpenTerminal {
                terminal_launch::open_terminal_at(&folder);
            } else {
                terminal_launch::open_terminal_admin_at(&folder);
            }
        }
        Command::ExportListing => {
            app.folder_export = Some(crate::app::folder_export_state::FolderExportState::open(
                app,
            ));
        }
        Command::RepairRecycleBin => app.start_recycle_bin_repair(),
        Command::CleanupDrive => {
            if let Some(root) = app.command_palette.cleanup_drive.clone() {
                app.open_cleanup_modal(root);
            }
        }
        Command::ManageTags => app.show_tag_manager = true,
        Command::BulkThumbnails => app.start_bulk_thumbnail_scan(),
        Command::MapNetworkDrive => app.start_network_drive_dialog(None),
        Command::DisconnectNetworkDrive => {
            let root = super::super::disk_analysis::current_drive_root(app);
            if let Some(root) = root {
                app.start_network_drive_dialog(Some(root.to_string_lossy().into_owned()));
            }
        }
        Command::AddNetworkLocation => app.start_network_location_wizard(),
        #[cfg(feature = "online-updates")]
        Command::CheckUpdates => check_updates(app, ctx),
        _ => unreachable!("only tool commands are dispatched here"),
    }
}

/// The result (up to date, error or the new version) is reported in Settings > About.
#[cfg(feature = "online-updates")]
fn check_updates(app: &mut ImageViewerApp, ctx: &egui::Context) {
    app.open_settings(crate::app::navigation_state::SettingsSection::About);
    app.updates.check(ctx);
}
