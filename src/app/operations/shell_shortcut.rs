//! Creates Windows shortcuts (.lnk) and reports the outcome to the user.
use crate::app::ImageViewerApp;
use crate::application::AppNotification;
use rust_i18n::t;
use std::path::Path;

impl ImageViewerApp {
    /// Creates a shortcut to `target` inside `destination`; the caller reloads the listing.
    pub(crate) fn create_shortcut_with_feedback(
        &mut self,
        target: &Path,
        destination: &Path,
    ) -> bool {
        match self.create_shell_shortcut(target, destination) {
            Ok(created) => {
                let name = created
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                self.notifications.push(AppNotification::info(
                    t!("operations.shortcut_created", name = name).to_string(),
                ));
                true
            }
            Err(error) => {
                self.notifications.push(AppNotification::error(
                    t!("operations.shortcut_create_failed", error = error).to_string(),
                ));
                false
            }
        }
    }
}
