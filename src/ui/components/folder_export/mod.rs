//! Three-panel export dialog: settings, available columns and export order.
//! Filesystem traversal and rendering live in the application layer.
mod available;
mod chrome;
mod footer;
mod order;
mod preview;
mod settings_panel;
mod sorting;
#[cfg(test)]
mod tests;
use crate::{
    app::{
        folder_export_state::{ExportStatus, FolderExportState},
        ImageViewerApp,
    },
    application::folder_export::{
        worker::{self, Destination},
        *,
    },
};
use eframe::egui;
use rust_i18n::t;
use std::sync::atomic::Ordering;

fn error_text(error: &ExportError) -> std::borrow::Cow<'static, str> {
    let key = match error {
        ExportError::Cancelled => "export_listing.cancelled",
        ExportError::Read => "export_listing.read_error",
        ExportError::Write => "export_listing.write_error",
        ExportError::TooLarge => "export_listing.too_large",
        ExportError::Exists => "export_listing.exists",
        ExportError::Worker => "export_listing.worker_error",
    };
    t!(key)
}

fn poll(state: &mut FolderExportState) {
    let Some(job) = state.job.as_ref() else {
        return;
    };
    let result = match job.result.try_recv() {
        Ok(result) => result,
        Err(crossbeam_channel::TryRecvError::Empty) => return,
        Err(crossbeam_channel::TryRecvError::Disconnected) => Err(ExportError::Worker),
    };
    let cancelled = job.progress.cancelled.load(Ordering::Relaxed);
    // File completion wins a cancellation that arrived after the atomic commit.
    state.status = Some(match result {
        Ok(result) => {
            let clipboard = result.clipboard.is_some();
            match result.clipboard {
                Some(_) if cancelled => ExportStatus::Failed(ExportError::Cancelled),
                Some(text) if clipboard_win::set_clipboard_string(&text).is_err() => {
                    ExportStatus::ClipboardFailed
                }
                _ => ExportStatus::Completed {
                    count: result.count,
                    skipped: result.skipped,
                    clipboard,
                },
            }
        }
        Err(error) => ExportStatus::Failed(error),
    });
    state.job = None;
}

fn start(state: &mut FolderExportState, ctx: &egui::Context) {
    let destination = if state.clipboard {
        Destination::Clipboard
    } else {
        let extension = state.options.format.extension();
        let Some(path) = rfd::FileDialog::new()
            .set_title(t!("export_listing.title"))
            .set_directory(&state.options.root)
            .set_file_name(format!("listing.{extension}"))
            .add_filter(extension.to_uppercase(), &[extension])
            .save_file()
        else {
            return;
        };
        let path = if path.extension().is_none() {
            path.with_extension(extension)
        } else {
            path
        };
        let overwrite = path.exists();
        if overwrite
            && rfd::MessageDialog::new()
                .set_title(t!("export_listing.title"))
                .set_description(t!("export_listing.overwrite"))
                .set_level(rfd::MessageLevel::Warning)
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                != rfd::MessageDialogResult::Yes
        {
            return;
        }
        Destination::File { path, overwrite }
    };
    state.options.selection = state.selected_only.then(|| state.selected_paths.clone());
    state.status = None;
    match worker::start(state.options.clone(), destination, ctx.clone()) {
        Ok(job) => state.job = Some(job),
        Err(error) => state.status = Some(ExportStatus::Failed(error)),
    }
}

/// Everything the report depends on, to drop a stale result once the user
/// changes the configuration.
#[derive(PartialEq)]
struct Configuration {
    selected_only: bool,
    clipboard: bool,
    contents: Contents,
    recursive: bool,
    calculate_sizes: bool,
    format: Format,
    csv_separator: CsvSeparator,
    tree: bool,
    columns: Vec<Field>,
    sort: crate::domain::file_entry::SortMode,
    descending: bool,
    folders: crate::domain::file_entry::FoldersPosition,
}

impl Configuration {
    fn of(state: &FolderExportState) -> Self {
        let options = &state.options;
        Self {
            selected_only: state.selected_only,
            clipboard: state.clipboard,
            contents: options.contents,
            recursive: options.recursive,
            calculate_sizes: options.calculate_sizes,
            format: options.format,
            csv_separator: options.csv_separator,
            tree: options.tree,
            columns: options
                .exported_indices()
                .into_iter()
                .map(|index| options.columns[index].field)
                .collect(),
            sort: options.sort,
            descending: options.descending,
            folders: options.folders,
        }
    }
}

/// Escape leaves an open popup or the search field before it closes the dialog.
fn escape_pressed(ctx: &egui::Context) -> bool {
    let searching = ctx
        .data(|data| data.get_temp::<bool>(available::search_focus_id()))
        .unwrap_or(false);
    !searching
        && !egui::Popup::is_any_open(ctx)
        && ctx.input(|input| {
            input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        pressed: true,
                        repeat: false,
                        ..
                    }
                )
            })
        })
}

/// Lays out the dialog inside the window. Returns the footer action and
/// whether the header's close button was clicked.
fn contents(ui: &mut egui::Ui, state: &mut FolderExportState) -> (footer::Action, bool) {
    ui.spacing_mut().scroll.floating = false;
    let colors = crate::ui::theme::settings_colors(ui.ctx());
    crate::ui::components::settings_ui::use_card_control_colors(ui, &colors);
    crate::ui::components::settings_ui::use_text_field_colors(ui);
    let item_spacing = ui.spacing().item_spacing.y;
    // Sections meet at their dividers.
    ui.spacing_mut().item_spacing.y = 0.0;
    let close = chrome::header(ui, state.job.is_some());
    chrome::divider(ui);
    chrome::source_bar(ui, &state.options.root);
    chrome::divider(ui);

    let body_height = (ui.available_height() - footer::height(ui)).max(0.0);
    let panels = chrome::panels(ui, body_height);
    let busy = state.job.is_some();
    let mut panel = |rect: egui::Rect| {
        let inner = rect.shrink2(egui::vec2(chrome::PADDING, 12.0));
        let mut panel = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        panel.set_clip_rect(ui.clip_rect().intersect(rect));
        panel.spacing_mut().item_spacing.y = item_spacing.max(6.0);
        panel.spacing_mut().interact_size.y = 28.0;
        if busy {
            panel.disable();
        }
        panel
    };
    settings_panel::render(&mut panel(panels.settings), state);
    available::render(&mut panel(panels.available), state);
    order::render(&mut panel(panels.order), state);

    chrome::divider(ui);
    (footer::render(ui, state), close)
}

pub(crate) fn render(app: &mut ImageViewerApp, ctx: &egui::Context) {
    let Some(mut state) = app.folder_export.take() else {
        return;
    };
    poll(&mut state);
    let escape = escape_pressed(ctx);
    chrome::backdrop(ctx);
    let before = Configuration::of(&state);
    let (action, close) = chrome::window(ctx)
        .show(ctx, |ui| contents(ui, &mut state))
        .and_then(|response| response.inner)
        .unwrap_or((footer::Action::None, false));
    if state.job.is_none() && Configuration::of(&state) != before {
        state.status = None;
    }
    if state.job.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    let cancel = |state: &FolderExportState| {
        if let Some(job) = &state.job {
            job.progress.cancelled.store(true, Ordering::Relaxed);
        }
    };
    // While exporting, the header's close button cancels, like Escape.
    let mut close = if close && state.job.is_some() {
        cancel(&state);
        false
    } else {
        close
    };
    match action {
        footer::Action::Export => {
            state.options.folder_sizes = app.folder_size_state.export_size_snapshot();
            start(&mut state, ctx);
        }
        footer::Action::Cancel => cancel(&state),
        footer::Action::Close => close = true,
        footer::Action::None => {}
    }
    if escape {
        if state.job.is_some() {
            cancel(&state);
        } else {
            close = true;
        }
    }
    if close {
        // Per-dialog UI memory must not leak into the next time it opens.
        ctx.data_mut(|data| {
            data.remove::<bool>(available::search_focus_id());
            data.remove::<usize>(order::drag_id());
        });
    } else {
        app.folder_export = Some(state);
    }
}
