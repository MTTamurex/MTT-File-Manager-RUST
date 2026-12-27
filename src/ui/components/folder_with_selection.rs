//! Ask for a name before submitting any filesystem work.
use crate::app::ImageViewerApp;
use crate::application::folder_with_selection::valid_folder_name;
use crate::ui::{dialog_input, theme};
use eframe::egui;
use rust_i18n::t;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};

pub(crate) struct Dialog {
    paths: Vec<PathBuf>,
    name: String,
    focus: bool,
    composing: bool,
    error: Option<String>,
    // Only the creation step owns the form. The operations panel owns the move.
    pending: Option<Receiver<Result<(), String>>>,
}

#[derive(Debug, PartialEq)]
enum Action {
    Wait,
    Submit,
    Close,
}

impl Dialog {
    pub(crate) fn new(paths: &[PathBuf]) -> Self {
        Self {
            paths: paths.to_vec(),
            name: String::new(),
            focus: true,
            composing: false,
            error: None,
            pending: None,
        }
    }

    fn failed(&mut self, message: String) {
        self.error = Some(message);
        self.pending = None;
        self.focus = true;
    }

    fn show(&mut self, ctx: &egui::Context, id: egui::Id) -> Action {
        if let Some(receiver) = &self.pending {
            match receiver.try_recv() {
                Ok(Ok(())) => return Action::Close,
                Ok(Err(message)) => self.failed(message),
                Err(TryRecvError::Disconnected) => {
                    self.failed(t!("operations.error_worker_unavailable").to_string());
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let frame = theme::effects::window_frame(ctx).inner_margin(16.0);
        let modal = egui::Modal::new(id).frame(frame).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 48.0).clamp(1.0, 420.0));
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 48.0).max(1.0))
                .min_scrolled_height(0.0)
                .auto_shrink([false, true])
                .show(ui, |ui| self.form(ui))
                .inner
        });
        if self.pending.is_some() {
            Action::Wait
        } else if modal.should_close() {
            Action::Close
        } else {
            modal.inner
        }
    }

    fn form(&mut self, ui: &mut egui::Ui) -> Action {
        let colors = theme::settings_colors(ui.ctx());
        ui.heading(t!("context_menu.folder_with_selection").trim_end_matches('…'));
        ui.add_space(6.0);
        ui.label(t!(
            "operations.folder_selection_count",
            count = self.paths.len()
        ));
        if let Some(parent) = self.paths.first().and_then(|path| path.parent()) {
            let path = parent.to_string_lossy();
            ui.add(
                egui::Label::new(egui::RichText::new(path.as_ref()).color(colors.secondary))
                    .truncate(),
            )
            .on_hover_text(path.as_ref());
        }
        ui.add_space(10.0);
        ui.label(t!("operations.folder_name"));
        let busy = self.pending.is_some();
        let focus = !busy && std::mem::take(&mut self.focus);
        let id = ui.id().with("folder_name");
        let enter = !busy && dialog_input::submit_on_enter(ui, id, focus, &mut self.composing);
        let editor = ui.add_enabled(
            !busy,
            egui::TextEdit::singleline(&mut self.name)
                .id(id)
                .hint_text(t!("operations.new_folder"))
                .desired_width(ui.available_width())
                .margin(egui::Margin::symmetric(8, 6)),
        );
        if focus {
            editor.request_focus();
        }
        if editor.changed() {
            self.error = None;
        }
        let valid = valid_folder_name(&self.name);
        if let Some(error) = &self.error {
            ui.colored_label(colors.warning, error);
        } else if !valid && !self.name.is_empty() && !self.composing {
            ui.colored_label(colors.warning, t!("operations.folder_name_invalid"));
        }
        ui.add_space(12.0);
        let enabled = valid && !busy && !self.composing && self.error.is_none();
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 32.0),
            egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
            |ui| {
                ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
                let create = ui.add_enabled(
                    enabled,
                    egui::Button::new(
                        egui::RichText::new(t!("operations.create_and_move"))
                            .color(theme::accent_text_color(ui.ctx())),
                    )
                    .wrap()
                    .fill(colors.accent)
                    .corner_radius(6)
                    .min_size(egui::vec2(0.0, 32.0)),
                );
                let cancel = ui.add_enabled(
                    !busy,
                    egui::Button::new(t!("tabs.save_group_cancel")).min_size(egui::vec2(0.0, 32.0)),
                );
                if busy {
                    ui.spinner();
                }
                if cancel.clicked() {
                    Action::Close
                } else if enabled && (enter || create.clicked()) {
                    Action::Submit
                } else {
                    Action::Wait
                }
            },
        )
        .inner
    }
}

pub(crate) fn render(app: &mut ImageViewerApp, ctx: &egui::Context) {
    let Some(mut dialog) = app.folder_with_selection.take() else {
        return;
    };
    let id = egui::Id::new("folder_with_selection");
    match dialog.show(ctx, id) {
        Action::Close => {
            crate::ui::held_keys::reserve_on_dismissal(ctx);
            dialog_input::surrender_focus(ctx, id);
            ctx.request_repaint();
            return;
        }
        Action::Submit => {
            match app.create_folder_with_selection(&dialog.paths, &dialog.name) {
                Ok(receiver) => dialog.pending = Some(receiver),
                Err(error) => dialog.failed(error),
            }
            ctx.request_repaint();
        }
        Action::Wait => {}
    }
    app.folder_with_selection = Some(dialog);
}

#[cfg(test)]
mod tests;
