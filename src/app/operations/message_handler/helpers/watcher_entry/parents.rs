use super::super::super::dual_panel_events::{folder_key_for_match, probed_folder_key};
use crate::domain::file_tag::normalize_tag_path_key;
use std::path::Path;

pub(super) fn belongs_to_panel(panel: &str, path: &Path) -> bool {
    // Only the navigation spelling can stand for a drive root. The parent
    // of a drive-relative event such as `D:file.txt` must stay drive-relative.
    Path::new(&normalize_tag_path_key(path))
        .parent()
        .is_some_and(|parent| folder_key_for_match(Path::new(panel)) == parent)
}

pub(super) fn same_parent(panel: &str, path: &Path) -> bool {
    // Normalize the whole event before splitting off the leaf, including
    // mixed separators in verbatim paths. Keep the case of every directory.
    probed_folder_key(path)
        .parent()
        .is_some_and(|parent| probed_folder_key(Path::new(panel)) == parent)
}

// A move can legitimately cross folders. A folded-only match on either
// side instead leaves both rows and the selection to the panel's reload.
pub(in super::super) fn rename_parents(panel: &str, old: &Path, new: &Path) -> Option<[bool; 2]> {
    let in_panel = |path: &Path| {
        if same_parent(panel, path) {
            Some(true)
        } else if belongs_to_panel(panel, path) {
            None
        } else {
            Some(false)
        }
    };
    Some([in_panel(old)?, in_panel(new)?])
}
