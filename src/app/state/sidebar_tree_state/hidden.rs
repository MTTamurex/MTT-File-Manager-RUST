use super::{entries_to_folder_nodes, FolderNode, SidebarTreeState};
use crate::infrastructure::directory_cache::ListingView;
use std::path::Path;
use std::sync::mpsc;

#[cfg(test)]
mod tests;

impl SidebarTreeState {
    pub fn set_show_hidden(&mut self, show: bool) {
        if self.show_hidden == show {
            return;
        }
        self.show_hidden = show;
        // All outstanding enumerations used the previous filter. Disconnect
        // their senders before reusing the same paths for new requests.
        (self.tx, self.rx) = mpsc::channel();
        self.loading.clear();
        self.children.clear();
        let expanded: Vec<_> = self.expanded.iter().cloned().collect();
        for path in expanded {
            self.load_children(&path);
        }
    }

    pub(super) fn cached_children(&self, path: &Path) -> Option<Vec<FolderNode>> {
        // A full listing can be filtered locally. A visible-only listing,
        // even an empty one published after the toggle, cannot reveal more.
        let view = self.show_hidden.then(|| ListingView {
            show_hidden: true,
            cloud: crate::infrastructure::onedrive::is_cloud_sync_path(path),
        });
        let (entries, _) = self.dir_cache.listing(path, view)?;
        Some(entries_to_folder_nodes(&entries, self.show_hidden))
    }
}
