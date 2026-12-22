//! Explicit active-pane targets: never use context-menu fallbacks or the current folder as a source.
use super::catalog::Command;
use crate::app::ImageViewerApp;
use crate::infrastructure::archive_create::CompressionFormat;
use std::path::{Path, PathBuf};

pub(super) fn selected_paths(app: &ImageViewerApp) -> Vec<PathBuf> {
    selection_paths(
        app.selected_file.as_ref().map(|item| &item.path),
        app.multi_selection.iter(),
    )
}

fn selection_paths<'a>(
    focused: Option<&PathBuf>,
    selected: impl Iterator<Item = &'a PathBuf>,
) -> Vec<PathBuf> {
    let mut paths: Vec<_> = selected.cloned().collect();
    if paths.is_empty() {
        paths.extend(focused.cloned());
    }
    paths
}

pub(super) fn supported_targets(paths: &[PathBuf]) -> bool {
    !paths.is_empty()
        && paths.iter().all(|path| {
            !path.as_os_str().is_empty()
                && !(path.has_root() && path.parent().is_none())
                && !crate::infrastructure::windows::is_drive_root_path(path)
                && !crate::domain::network_path::is_network_location_root(path)
                && !crate::domain::special_paths::is_virtual_path(&path.to_string_lossy())
        })
}

pub(super) fn execute(app: &mut ImageViewerApp, command: Command) {
    let paths = selected_paths(app);
    match command {
        Command::Copy => app.copy_paths_to_clipboard(&paths),
        Command::Cut => app.cut_paths_to_clipboard(&paths),
        Command::Delete => {
            app.delete_with_shell_for_paths(&paths);
        }
        // Recycled items must go through the Recycle Bin's own deletion, as its menu does.
        Command::DeletePermanently if app.navigation_state.is_recycle_bin_view => {
            app.delete_permanently(&paths);
        }
        Command::DeletePermanently => {
            app.delete_permanently_for_paths(&paths);
        }
        Command::Paste => {
            // command_paste(None) targets the current folder only when no stale
            // right-click targets are present. Do not retarget to a selected subfolder.
            app.context_menu.target_paths.clear();
            app.command_paste(None);
        }
        Command::CopyPath => app.copy_paths_as_text_to_clipboard(&paths),
        Command::MoveTo => app.move_paths_to_folder(&paths),
        Command::AddToShelf => app.add_paths_to_shelf(paths),
        Command::CompressZip => app.begin_compression(&paths, CompressionFormat::Zip),
        Command::RestoreFromRecycleBin => app.restore_from_recycle_bin(&paths),
        Command::EmptyRecycleBin => app.empty_recycle_bin(),
        Command::OpenWith | Command::OpenItemLocation | Command::CreateShortcut => {
            if let [path] = paths.as_slice() {
                single(app, command, path);
            }
        }
        _ => unreachable!("only selection file commands are dispatched here"),
    }
}

fn single(app: &mut ImageViewerApp, command: Command, path: &Path) {
    match command {
        Command::OpenWith => {
            if let Some(hwnd) = app.native_hwnd {
                if let Err(error) =
                    crate::application::file_operations::open_with_dialog(path, Some(hwnd))
                {
                    log::warn!(
                        "Open with dialog failed for '{}': {}",
                        path.display(),
                        error
                    );
                }
            }
        }
        Command::OpenItemLocation => app.open_item_location(path),
        _ => {
            let target = app.resolve_network_location_path(path);
            let destination = PathBuf::from(&app.navigation_state.current_path);
            if app.create_shortcut_with_feedback(&target, &destination) {
                app.load_folder(false);
            }
        }
    }
}

#[cfg(test)]
mod tests;
