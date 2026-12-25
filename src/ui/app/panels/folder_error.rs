use crate::app::state::{FolderLoadErrorKind, ImageViewerApp};
use eframe::egui;

mod restricted;

/// Back must run after the pane owns the active tab and its folder watcher.
pub(super) struct Back;

pub(super) fn render(app: &mut ImageViewerApp, ui: &mut egui::Ui) -> Option<Back> {
    let error = app.folder_load_error.as_ref()?;
    let message = match error.kind {
        FolderLoadErrorKind::AccessDenied => {
            let displayed = error
                .grant_target
                .as_ref()
                .map(|target| target.display_path())
                .unwrap_or_else(|| error.path.to_string_lossy().into_owned());
            let state = restricted::State {
                path: &displayed,
                verified: error.grant_target.is_some(),
                can_go_back: app.can_go_back(),
                pending: app.folder_access_pending(),
                status: app.folder_access_status(),
            };
            match restricted::show(ui, app.generation, state) {
                Some(restricted::Action::Back) => return Some(Back),
                Some(restricted::Action::Grant) => app.start_folder_access(),
                None => {}
            }
            return None;
        }
        FolderLoadErrorKind::NotFound => rust_i18n::t!("panels.folder_not_found"),
        FolderLoadErrorKind::LockedVolume => rust_i18n::t!("panels.drive_locked"),
        FolderLoadErrorKind::Other => rust_i18n::t!("panels.folder_load_failed"),
    };
    ui.centered_and_justified(|ui| {
        ui.vertical_centered(|ui| {
            ui.label(message.to_string());
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(error.path.display().to_string())
                    .size(11.0)
                    .color(egui::Color32::from_gray(130)),
            );
        });
    });
    None
}
