use super::super::panel_tab_cache::is_filesystem_panel_path;
use crate::app::navigation_state::NavigationState;
use crate::app::state::{ImageViewerApp, ItemsRebuildSignature};
use crate::domain::file_entry::{is_archive_extension, FileEntry};
use std::path::PathBuf;

fn is_folder(path: &str, computer: bool, recycle_bin: bool) -> bool {
    !computer && !recycle_bin && is_filesystem_panel_path(path) && !is_archive_extension(path)
}

/// Retire a completed request and report whether to reconcile the visible focus.
pub(super) fn finish_rebuild_selection(
    pending: &mut Option<PathBuf>,
    selected: bool,
    is_loading_folder: bool,
    view: &ItemsRebuildSignature,
) -> bool {
    if pending.is_none() {
        return true;
    }
    if !selected && is_loading_folder {
        return false; // The target may arrive in a later batch.
    }
    *pending = None;

    // A filtered rename can leave a different file at the old focus index.
    !selected && is_folder(&view.path, view.is_computer_view, view.is_recycle_bin_view)
}

// The user can change the range while the worker sorts. Take the live row
// just before replacing it, retiring even an out-of-bounds index.
pub(super) fn take_anchor(
    nav: &NavigationState,
    items: &[FileEntry],
    selection_len: usize,
    anchor: &mut Option<usize>,
) -> Option<PathBuf> {
    if selection_len <= 1
        || !is_folder(
            &nav.current_path,
            nav.is_computer_view,
            nav.is_recycle_bin_view,
        )
    {
        return None;
    }
    items.get(anchor.take()?).map(|item| item.path.clone())
}

pub(super) fn restore_anchor(
    path: Option<PathBuf>,
    items: &[FileEntry],
    selection_len: usize,
    anchor: &mut Option<usize>,
) {
    // An explicit selection owns its new anchor. A filtered focus can also
    // have cleared the selection. Never fall back to a case variant.
    if selection_len > 1 && anchor.is_none() {
        *anchor = path.and_then(|path| items.iter().position(|item| item.path == path));
    }
}

impl ImageViewerApp {
    pub(super) fn take_rebuild_anchor(&mut self) -> Option<PathBuf> {
        take_anchor(
            &self.navigation_state,
            &self.items,
            self.multi_selection.len(),
            &mut self.selection_anchor,
        )
    }

    pub(super) fn restore_rebuild_anchor(&mut self, path: Option<PathBuf>) {
        restore_anchor(
            path,
            &self.items,
            self.multi_selection.len(),
            &mut self.selection_anchor,
        );
    }

    pub(in super::super) fn rebuild_inactive_items_inline(&mut self) {
        let anchor = self.take_rebuild_anchor();
        self.filter_items();
        self.restore_rebuild_anchor(anchor);
    }
}
