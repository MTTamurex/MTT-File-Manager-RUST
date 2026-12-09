//! Opening MTT's Properties windows and serving what they ask of the main window.
use crate::app::properties::clamp_size;
use crate::app::properties::model::Request;
use crate::app::state::ImageViewerApp;
use crate::infrastructure::windows::file_properties::PropertiesTarget;
use std::path::PathBuf;

impl ImageViewerApp {
    /// Opens MTT's Properties window, or Windows' sheet for items it does not cover.
    pub(crate) fn open_properties(&mut self, paths: Vec<PathBuf>) {
        let paths: Vec<PathBuf> = paths
            .into_iter()
            .map(|path| self.resolve_network_location_path(&path))
            .collect();
        match PropertiesTarget::classify(&paths) {
            Some(target) => self.properties_windows.open(target),
            None => self.show_properties_for_paths(paths),
        }
    }

    /// Runs every frame of the main window.
    pub(crate) fn process_properties_requests(&mut self) {
        for request in self.properties_windows.take_requests() {
            match request {
                Request::Rename { path, new_name } => {
                    self.rename_path_with_shell(path, new_name);
                }
                Request::WindowsSheet(paths) => self.show_properties_for_paths(paths),
                Request::SaveSize(size) => {
                    let size = clamp_size(size);
                    if self.layout.properties_window_size != Some(size) {
                        self.layout.properties_window_size = Some(size);
                        self.save_preferences();
                    }
                }
            }
        }
    }
}
