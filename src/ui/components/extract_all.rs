//! Destination prompt for a single archive. Filesystem work starts on submit.
use crate::app::{dual_panel::ActivePanel, ImageViewerApp};
use crate::infrastructure::archive_extract::{suggested_destination, valid_destination};
use crate::infrastructure::windows::shell_operations::comparable_path;
use crate::ui::{dialog_input, svg_icons::SvgIconManager, theme};
use crate::workers::archive_extraction_worker::ExtractAllRequest;
use eframe::egui::{
    self,
    text::{CCursor, CCursorRange},
};
use rust_i18n::t;
use std::path::{Path, PathBuf};

pub(crate) struct Dialog {
    archive: PathBuf,
    panel: ActivePanel,
    destination: String,
    open_when_done: bool,
    focus: bool,
    composing: bool,
}

#[derive(Debug, PartialEq)]
enum Action {
    Wait,
    Browse,
    Submit,
    Close,
}

impl Dialog {
    pub(crate) fn new(archive: &Path, panel: ActivePanel) -> Self {
        Self {
            archive: archive.to_owned(),
            panel,
            destination: suggested_destination(archive)
                .and_then(|path| path.into_os_string().into_string().ok())
                .unwrap_or_default(),
            open_when_done: false,
            focus: true,
            composing: false,
        }
    }

    fn browse(&mut self) {
        let mut picker = rfd::FileDialog::new().set_title(t!("extract.destination").as_ref());
        if let Some(parent) = Path::new(&self.destination)
            .parent()
            .filter(|path| valid_destination(path))
            .or_else(|| self.archive.parent())
        {
            picker = picker.set_directory(parent);
        }
        if let Some(folder) = picker.pick_folder() {
            self.destination = folder.into_os_string().into_string().unwrap_or_default();
        }
        self.focus = true;
    }

    fn show(&mut self, ctx: &egui::Context, icons: &mut SvgIconManager, id: egui::Id) -> Action {
        let frame = theme::effects::window_frame(ctx).inner_margin(18.0);
        let modal = egui::Modal::new(id).frame(frame).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 52.0).clamp(1.0, 510.0));
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 52.0).max(1.0))
                .min_scrolled_height(0.0)
                .auto_shrink([false, true])
                .show(ui, |ui| self.form(ui, icons))
                .inner
        });
        if modal.should_close() {
            Action::Close
        } else {
            modal.inner
        }
    }

    fn form(&mut self, ui: &mut egui::Ui, icons: &mut SvgIconManager) -> Action {
        let colors = theme::settings_colors(ui.ctx());
        ui.horizontal(|ui| {
            if let Some(icon) = icons.get_icon(ui.ctx(), "extract_all", 32, colors.text.to_array())
            {
                ui.image((icon.id(), egui::Vec2::splat(32.0)));
            }
            ui.vertical(|ui| {
                ui.heading(t!("context_menu.extract_all").trim_end_matches(['.', '…']));
                let name = self
                    .archive
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                ui.add(
                    egui::Label::new(egui::RichText::new(name.as_ref()).color(colors.secondary))
                        .truncate(),
                )
                .on_hover_text(self.archive.to_string_lossy().as_ref());
            });
        });
        ui.add_space(14.0);
        ui.label(t!("extract.destination"));
        ui.add_space(2.0);
        let (browse, enter) = ui
            .allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 32.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    let browse = ui.add(
                        egui::Button::new(t!("extract.browse")).min_size(egui::vec2(90.0, 32.0)),
                    );
                    (browse.clicked(), self.destination_editor(ui))
                },
            )
            .inner;
        let destination = Path::new(&self.destination);
        let valid = valid_destination(destination)
            && !Path::new(&comparable_path(destination))
                .starts_with(comparable_path(&self.archive));
        if !valid && !self.destination.is_empty() && !self.composing {
            ui.colored_label(colors.warning, t!("extract.invalid_destination"));
        }
        ui.add_space(8.0);
        ui.checkbox(&mut self.open_when_done, t!("extract.open_when_done"));
        ui.add_space(12.0);
        ui.separator();
        ui.add_space(6.0);
        let enabled = valid && !self.composing;
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 32.0),
            egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
            |ui| {
                ui.spacing_mut().button_padding = egui::vec2(12.0, 6.0);
                let size = egui::vec2(90.0, 32.0);
                let extract = ui.add_enabled(
                    enabled,
                    egui::Button::new(
                        egui::RichText::new(t!("extract.submit"))
                            .color(theme::accent_text_color(ui.ctx())),
                    )
                    .fill(colors.accent)
                    .corner_radius(6)
                    .min_size(size),
                );
                if ui
                    .add(egui::Button::new(t!("extract.cancel_tooltip")).min_size(size))
                    .clicked()
                {
                    Action::Close
                } else if browse {
                    Action::Browse
                } else if enabled && (enter || extract.clicked()) {
                    Action::Submit
                } else {
                    Action::Wait
                }
            },
        )
        .inner
    }

    fn destination_editor(&mut self, ui: &mut egui::Ui) -> bool {
        let id = ui.id().with("destination");
        let focus = std::mem::take(&mut self.focus);
        let enter = dialog_input::submit_on_enter(ui, id, focus, &mut self.composing);
        let editor = ui.add_sized(
            [ui.available_width(), 32.0],
            egui::TextEdit::singleline(&mut self.destination)
                .id(id)
                .horizontal_align(egui::Align::Min)
                .vertical_align(egui::Align::Center)
                .margin(egui::Margin::symmetric(8, 6)),
        );
        if focus {
            editor.request_focus();
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::two(
                CCursor::new(0),
                CCursor::new(self.destination.chars().count()),
            )));
            state.store(ui.ctx(), id);
        }
        enter
    }

    fn into_request(self) -> ExtractAllRequest {
        ExtractAllRequest {
            archive: self.archive,
            dest_folder: self.destination.into(),
            open_in: self.open_when_done.then_some(self.panel),
        }
    }
}

pub(crate) fn render(app: &mut ImageViewerApp, ctx: &egui::Context) {
    let Some(mut dialog) = app.extract_all_dialog.take() else {
        return;
    };
    let id = egui::Id::new("extract_all_dialog");
    match dialog.show(ctx, &mut app.svg_icon_manager, id) {
        Action::Wait => app.extract_all_dialog = Some(dialog),
        Action::Browse => {
            dialog.browse();
            app.extract_all_dialog = Some(dialog);
            ctx.request_repaint();
        }
        action @ (Action::Submit | Action::Close) => {
            crate::ui::held_keys::reserve_on_dismissal(ctx);
            dialog_input::surrender_focus(ctx, id);
            if action == Action::Submit {
                app.begin_extract_all(dialog.into_request());
            }
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests;
