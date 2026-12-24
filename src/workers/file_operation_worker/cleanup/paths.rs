//! Resolve panel aliases only for the open-folder guard. Operations still
//! start from the original, non-following cleanup path.

use super::super::{sanitize_operation_path, validate_no_reparse_points};
use crate::domain::cleanup::CleanupCandidate;
use crate::infrastructure::cleanup_rules::{valid_cleanup_root, valid_panel_path, volume_key};
use crate::infrastructure::cleanup_scan::pinned_root_identity;
use crate::infrastructure::delete_engine::permanent::{pin_ancestors, FolderPins};
use crate::infrastructure::windows::shell_operations::comparable_path;
use crate::infrastructure::windows::{detect_drive_type, DriveType};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct OpenPaths(HashSet<PathBuf>);

impl OpenPaths {
    pub(super) fn contains(&self, path: &Path) -> bool {
        !self.0.is_empty() && self.0.contains(Path::new(&comparable_path(path)))
    }
}

/// The UI already checked the displayed names. Resolve short names and
/// junctions here so opening a tab cannot block the UI on filesystem I/O.
/// Each run handles one volume. Do not visit unrelated network shares.
pub(super) fn resolved_open_paths(
    open: &[PathBuf],
    first: Option<&CleanupCandidate>,
    cancelled: &dyn Fn() -> bool,
) -> OpenPaths {
    let mut protected = OpenPaths::default();
    let Some(drive) = first.and_then(|item| volume_key(&item.path)) else {
        return protected;
    };
    for path in open {
        if cancelled() {
            break;
        }
        let Some(volume) = volume_key(path) else {
            continue;
        };
        if volume != drive
            && (!volume.ends_with(':') || detect_drive_type(&volume) != DriveType::Fixed)
        {
            continue;
        }
        // Archive tabs can point below a file. Use the nearest physical
        // component even when the internal archive path is virtual.
        let absolute = std::path::absolute(path).ok();
        let Some(actual) = absolute
            .as_deref()
            .unwrap_or(path)
            .ancestors()
            .take_while(|_| !cancelled())
            .filter(|p| valid_panel_path(p))
            .find_map(|p| p.canonicalize().ok())
        else {
            continue;
        };
        for parent in Path::new(&comparable_path(&actual)).ancestors() {
            if !protected.0.insert(parent.to_owned()) {
                break;
            }
        }
    }
    protected
}

/// Keep the original directory chain in place through the operation. Resolve
/// a missing parent the same way as an item that disappeared during review.
pub(super) fn validated_path(
    item: &CleanupCandidate,
    pins: &mut FolderPins,
) -> Result<Option<PathBuf>, &'static str> {
    let path = &item.path;
    if !valid_cleanup_root(path) {
        return Err("rejected");
    }
    let parent = path
        .parent()
        .filter(|dir| valid_cleanup_root(dir))
        .ok_or("rejected")?;
    if let Err(error) = pin_ancestors(parent, pins) {
        return match error.kind() {
            std::io::ErrorKind::NotFound => Ok(None),
            _ if validate_no_reparse_points(parent).is_err() => Err("reparse_point"),
            std::io::ErrorKind::PermissionDenied => Err("access_denied"),
            _ => Err("unavailable"),
        };
    }
    let current = pinned_root_identity(parent, pins).ok_or("unavailable")?;
    if current != item.root_identity {
        return Err("modified_since_scan");
    }
    sanitize_operation_path(path)
        .map(Some)
        .map_err(|_| "rejected")
}
