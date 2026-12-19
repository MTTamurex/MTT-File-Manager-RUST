use super::run_in_context_panel;
use crate::app::ImageViewerApp;
use crate::application::context_menu::ContextMenuState;
use std::path::{Path, PathBuf};

fn folder_target(menu: &ContextMenuState) -> Option<&Path> {
    if !menu.is_empty_area {
        return None;
    }
    menu.operation_directory
        .as_deref()
        .or_else(|| menu.target_paths.first().map(|path| path.as_path()))
}

fn drive_cmd_target(menu: &ContextMenuState, command: &str) -> Option<PathBuf> {
    // In This PC the operation directory is a virtual view, not the clicked drive.
    match (command, menu.target_paths.as_slice()) {
        ("open_cmd" | "open_cmd_admin", [drive]) if !menu.is_empty_area => {
            crate::infrastructure::windows::normalize_drive_root_path(drive).map(PathBuf::from)
        }
        _ => None,
    }
}

pub(super) fn handle(app: &mut ImageViewerApp, menu: &ContextMenuState, command: &str) -> bool {
    if matches!(command, "open_cmd" | "open_cmd_admin" | "folder_properties") {
        let target = folder_target(menu)
            .map(|path| app.resolve_network_location_path(path))
            .or_else(|| drive_cmd_target(menu, command));
        if let Some(path) = target {
            if crate::app::operations::file_operation_policy::path_accepts_file_children(&path) {
                if command == "folder_properties" {
                    app.open_properties(vec![path]);
                } else if let Err(error) = crate::infrastructure::windows::command_prompt::open(
                    &path,
                    command == "open_cmd_admin",
                    app.native_hwnd,
                ) {
                    app.notifications.error(
                        rust_i18n::t!("context_menu.cmd_error", error = error.to_string())
                            .to_string(),
                    );
                }
            }
        }
        return true;
    }
    if command == "refresh_view"
        || command.starts_with("view:")
        || command.starts_with("sort:")
        || command.starts_with("sort_direction:")
    {
        run_in_context_panel(app, menu.origin_panel_is_left, |app| {
            crate::app::operations::context_menu::background::handle_view_command(app, command);
        });
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    #[test]
    fn both_cmd_actions_use_the_clicked_drive_in_this_pc_and_the_sidebar() {
        let mut computer = ContextMenuState::new();
        computer.open(egui::Pos2::ZERO, Some(0), vec![r"D:\".into()], false);
        computer.operation_directory = Some(crate::domain::special_paths::COMPUTER_VIEW_ID.into());
        let mut sidebar = ContextMenuState::new();
        sidebar.open_for_sidebar_tree(egui::Pos2::ZERO, "d:".into());

        for menu in [&computer, &sidebar] {
            for command in ["open_cmd", "open_cmd_admin"] {
                assert_eq!(
                    drive_cmd_target(menu, command).as_deref(),
                    Some(Path::new(r"D:\"))
                );
            }
            assert_eq!(drive_cmd_target(menu, "folder_properties"), None);
        }
    }

    #[test]
    fn drive_cmd_requires_one_selected_root() {
        let mut menu = ContextMenuState::new();
        for paths in [
            vec![r"D:\Folder".into()],
            vec![r"C:\".into(), r"D:\".into()],
        ] {
            menu.open(egui::Pos2::ZERO, None, paths, false);
            assert_eq!(drive_cmd_target(&menu, "open_cmd"), None);
        }
        menu.open(egui::Pos2::ZERO, None, vec![r"D:\".into()], true);
        assert_eq!(drive_cmd_target(&menu, "open_cmd_admin"), None);
        assert_eq!(folder_target(&menu), Some(Path::new(r"D:\")));
    }

    #[test]
    fn background_target_uses_captured_directory_not_a_previous_selection() {
        let mut menu = ContextMenuState::new();
        menu.open(
            egui::Pos2::ZERO,
            None,
            vec![PathBuf::from(r"D:\Folder")],
            true,
        );
        menu.target_paths = vec![PathBuf::from(r"C:\Other\file.txt")];
        assert_eq!(folder_target(&menu), Some(Path::new(r"D:\Folder")));
    }

    #[test]
    fn selected_item_is_not_a_folder_background_target() {
        let mut menu = ContextMenuState::new();
        menu.open(
            egui::Pos2::ZERO,
            None,
            vec![PathBuf::from(r"C:\Folder\file.txt")],
            false,
        );
        assert_eq!(folder_target(&menu), None);
    }
}
