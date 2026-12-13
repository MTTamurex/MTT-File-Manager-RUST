//! Tool commands that act on the active pane's current folder.
use crate::app::command_palette::catalog::Command;
use crate::app::ImageViewerApp;
use crate::infrastructure::windows::terminal_launch;
use std::path::Path;

pub(super) fn execute(app: &mut ImageViewerApp, command: Command) {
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
        _ => unreachable!("only folder tool commands are dispatched here"),
    }
}
