//! Resolve drive targets from the active pane, independently of context menus.
use crate::app::ImageViewerApp;
use crate::application::disk_analysis_policy::supports_disk_analysis;
use crate::domain::file_entry::DriveInfo;
use crate::domain::special_paths::COMPUTER_VIEW_ID;
use crate::infrastructure::windows::normalize_drive_root_path;
use rustc_hash::FxHashSet;
use std::path::{Component, Path, PathBuf, Prefix};

/// Use an explicitly selected drive in This PC, or the containing drive elsewhere.
pub(super) fn target_drive_root(
    current: &Path,
    selected_paths: &FxHashSet<PathBuf>,
) -> Option<String> {
    if current == Path::new(COMPUTER_VIEW_ID) {
        // Ctrl-click can deselect the last drive while leaving keyboard focus on it.
        if selected_paths.len() != 1 {
            return None;
        }
        normalize_drive_root_path(selected_paths.iter().next()?)
    } else {
        drive_letter(current).map(|letter| format!("{letter}:\\"))
    }
}

/// Root (`X:\`) of the local drive holding the current location; no disk access.
pub(super) fn current_drive_root(app: &ImageViewerApp) -> Option<PathBuf> {
    drive_letter(Path::new(&app.navigation_state.current_path))
        .map(|letter| PathBuf::from(format!("{letter}:\\")))
}

fn drive_letter(path: &Path) -> Option<char> {
    let mut components = path.components();
    let Component::Prefix(prefix) = components.next()? else {
        return None;
    };
    let letter = match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) if letter.is_ascii_alphabetic() => {
            (letter as char).to_ascii_uppercase()
        }
        _ => return None,
    };
    (components.next() == Some(Component::RootDir)).then_some(letter)
}

pub(super) fn analyzer_drive(
    root: &str,
    cached_info: impl FnOnce(&str) -> Option<DriveInfo>,
) -> Option<char> {
    // UI eligibility uses the existing asynchronous cache, not synchronous
    // volume queries on every frame. Missing metadata fails closed until refreshed.
    let info = cached_info(root)?;
    let root = Path::new(root);
    let letter = drive_letter(root)?;
    supports_disk_analysis(root, info.drive_type, &info.file_system).then_some(letter)
}

#[cfg(test)]
mod tests;
