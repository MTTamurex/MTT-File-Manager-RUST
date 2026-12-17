//! Drops cached file icons after a file-type association changes, so a new
//! default app's icon shows without restarting.
use crate::app::ImageViewerApp;

impl ImageViewerApp {
    pub(crate) fn poll_association_changes(&mut self) {
        if !crate::infrastructure::windows::association_changes::take_change() {
            return;
        }
        log::debug!("[ICONS] File association changed; reloading file icons");
        // Icon workers drop their shared extension cache on their own when
        // the association generation moves.
        self.item_icon_loader.clear_file_icons();
        self.loading_icons.clear();
        self.loading_extensions.clear();
        self.failed_extensions.clear();
        self.failed_icons.clear();
        self.ui_ctx.request_repaint();
    }
}
