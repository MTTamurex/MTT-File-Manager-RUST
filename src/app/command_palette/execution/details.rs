//! Details computed for the selection; results appear in the details preview panel.
use crate::app::command_palette::catalog::Command;
use crate::app::ImageViewerApp;

pub(super) fn execute(app: &mut ImageViewerApp, command: Command) {
    let Some(path) = super::super::file_actions::selected_paths(app).pop() else {
        return;
    };
    // The result is shown only in the panel, so make sure it is visible.
    if !app.preview_panel_visible() {
        app.toggle_preview_panel();
    }
    match command {
        Command::FileHash => app.enqueue_file_hash_for_selected(path),
        Command::FolderSize => {
            app.folder_size_state
                .request_panel_refresh(path, std::time::Instant::now());
        }
        _ => unreachable!("only selection detail commands are dispatched here"),
    }
}
