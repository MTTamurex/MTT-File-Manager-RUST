//! Image actions of the header bar. The groups are drawn into a right-to-left
//! layout, so each function adds its buttons from the rightmost one.
//! While cropping, the edit and file groups become the crop controls.

use crate::image_viewer::loader::ExportImageFormat;
use crate::ui::components::settings_ui::{tool_separator, SettingsIcon, ToolButton};
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

pub(super) const ITEM_SPACING: f32 = 2.0;
const GROUP_SPACING: f32 = 6.0;
/// The crop hint is shown only while this much room stays free for the file name.
const CROP_HINT_MIN_FREE_WIDTH: f32 = 520.0;

pub(super) enum ToolbarAction {
    Previous,
    Next,
    RotateLeft,
    RotateRight,
    BeginCrop,
    ResetCrop,
    SaveCrop,
    SaveCropAs(ExportImageFormat),
    CancelCrop,
    Convert(ExportImageFormat),
    Copy,
    Delete,
    SetWallpaper,
    FullScreen,
}

/// Which toolbar actions can run right now.
pub(super) struct Availability {
    pub(super) cropping: bool,
    crop_saving: bool,
    crop_locked: bool,
    /// Navigation, rotation, conversion and wallpaper: blocked only by crop
    /// and retargeting.
    pub(super) transform: bool,
    /// Copy, delete and starting a crop also need a displayed image and no
    /// other file operation running.
    image_actions: bool,
    has_image: bool,
}

impl super::DedicatedImageViewerApp {
    pub(super) fn availability(&self) -> Availability {
        let cropping = self.crop_is_active();
        let crop_saving = self.crop_is_saving();
        let retargeting = self.retarget_sequence_rx.is_some();
        let transform = !cropping && !crop_saving && !retargeting;
        Availability {
            cropping,
            crop_saving,
            crop_locked: crop_saving || self.crop_confirmation_open(),
            transform,
            image_actions: transform
                && self.has_current_texture()
                && !self.copy_in_progress
                && !self.deletion.in_progress()
                && !self.conversion_in_progress
                && !self.wallpaper_in_progress,
            has_image: self.has_current_texture(),
        }
    }

    /// Full screen, at the right end of the bar.
    pub(super) fn view_group(
        &self,
        ui: &mut egui::Ui,
        state: &Availability,
    ) -> Option<ToolbarAction> {
        ToolButton::new(
            SettingsIcon::FullScreen,
            &t!("imageviewer.fullscreen_tooltip"),
        )
        .enabled(state.has_image && state.transform)
        .show(ui)
        .clicked()
        .then_some(ToolbarAction::FullScreen)
    }

    /// File, edit and transform groups (or the crop controls), right to left,
    /// each preceded by a separator.
    pub(super) fn action_groups(
        &self,
        ui: &mut egui::Ui,
        state: &Availability,
    ) -> Option<ToolbarAction> {
        let mut action = None;
        if state.cropping {
            self.crop_group(ui, state, &mut action);
        } else {
            self.file_group(ui, state, &mut action);
            group_separator(ui);
            self.edit_group(ui, state, &mut action);
        }
        self.transform_group(ui, state, &mut action);
        group_separator(ui);
        action
    }

    fn transform_group(
        &self,
        ui: &mut egui::Ui,
        state: &Availability,
        action: &mut Option<ToolbarAction>,
    ) {
        if self.rotation != 0 {
            let colors = theme::settings_colors(ui.ctx());
            ui.label(egui::RichText::new(format!("{}°", self.rotation)).color(colors.secondary));
            ui.add_space(4.0);
        }
        let right = ToolButton::new(SettingsIcon::RotateRight, &t!("imageviewer.rotate_cw"))
            .enabled(state.transform)
            .show(ui);
        if right.clicked() {
            *action = Some(ToolbarAction::RotateRight);
        }
        let left = ToolButton::new(SettingsIcon::RotateLeft, &t!("imageviewer.rotate_ccw"))
            .enabled(state.transform)
            .show(ui);
        if left.clicked() {
            *action = Some(ToolbarAction::RotateLeft);
        }
    }

    fn edit_group(
        &self,
        ui: &mut egui::Ui,
        state: &Availability,
        action: &mut Option<ToolbarAction>,
    ) {
        let convert = ToolButton::new(SettingsIcon::Transfer, &t!("imageviewer.convert_tooltip"))
            .enabled(
                state.transform
                    && !self.sequence.entries.is_empty()
                    && !self.conversion_in_progress,
            )
            .show(ui);
        if let Some(format) = format_menu(
            &convert,
            "image_viewer_convert_menu",
            ExportImageFormat::ALL,
        ) {
            *action = Some(ToolbarAction::Convert(format));
        }

        let crop = ToolButton::new(SettingsIcon::Crop, &t!("imageviewer.crop_tooltip"))
            .enabled(state.image_actions && self.startup_sequence_rx.is_none())
            .show(ui);
        if crop.clicked() {
            *action = Some(ToolbarAction::BeginCrop);
        }
    }

    fn file_group(
        &self,
        ui: &mut egui::Ui,
        state: &Availability,
        action: &mut Option<ToolbarAction>,
    ) {
        if self.current_path().is_some() {
            let wallpaper =
                ToolButton::new(SettingsIcon::Display, &t!("imageviewer.set_wallpaper"))
                    .enabled(state.transform && !self.wallpaper_in_progress)
                    .show(ui);
            if wallpaper.clicked() {
                *action = Some(ToolbarAction::SetWallpaper);
            }
        }
        let delete = ToolButton::new(SettingsIcon::Delete, &t!("imageviewer.delete_tooltip"))
            .enabled(state.image_actions && self.startup_sequence_rx.is_none())
            .destructive()
            .show(ui);
        if delete.clicked() {
            *action = Some(ToolbarAction::Delete);
        }
        let copy = ToolButton::new(SettingsIcon::Copy, &t!("imageviewer.copy_tooltip"))
            .enabled(state.image_actions)
            .show(ui);
        if copy.clicked() {
            *action = Some(ToolbarAction::Copy);
        }
    }

    fn crop_group(
        &self,
        ui: &mut egui::Ui,
        state: &Availability,
        action: &mut Option<ToolbarAction>,
    ) {
        let has_selection = self.crop_has_selection();

        let cancel_label = t!("imageviewer.cancel");
        let cancel = ToolButton::new(SettingsIcon::Close, &cancel_label)
            .label(&cancel_label)
            .enabled(!state.crop_locked)
            .show(ui);
        if cancel.clicked() {
            *action = Some(ToolbarAction::CancelCrop);
        }

        let save_as_label = t!("imageviewer.save_as");
        let save_as = ToolButton::new(SettingsIcon::Export, &save_as_label)
            .label(&save_as_label)
            .enabled(has_selection && !state.crop_locked)
            .show(ui);
        if let Some(format) = format_menu(
            &save_as,
            "image_viewer_crop_save_as_menu",
            ExportImageFormat::RASTER_ALL,
        ) {
            *action = Some(ToolbarAction::SaveCropAs(format));
        }

        let can_overwrite = self.crop_can_overwrite();
        let save_label = t!("imageviewer.save");
        let save_tooltip = if can_overwrite {
            save_label.clone()
        } else {
            t!("imageviewer.crop_save_as_only")
        };
        let save = ToolButton::new(SettingsIcon::CheckCircle, &save_tooltip)
            .label(&save_label)
            .enabled(has_selection && can_overwrite && !state.crop_locked)
            .show(ui);
        if save.clicked() {
            *action = Some(ToolbarAction::SaveCrop);
        }

        let reset_label = t!("imageviewer.crop_reset");
        let reset = ToolButton::new(SettingsIcon::Refresh, &reset_label)
            .label(&reset_label)
            .enabled(has_selection && !state.crop_saving)
            .show(ui);
        if reset.clicked() {
            *action = Some(ToolbarAction::ResetCrop);
        }

        if ui.available_width() > CROP_HINT_MIN_FREE_WIDTH {
            let colors = theme::settings_colors(ui.ctx());
            ui.add_space(GROUP_SPACING);
            ui.label(egui::RichText::new(t!("imageviewer.crop_hint")).color(colors.secondary));
        }
        group_separator(ui);
    }

    pub(super) fn apply_toolbar_action(&mut self, action: ToolbarAction, ctx: &egui::Context) {
        match action {
            ToolbarAction::Previous => self.navigate_prev(ctx),
            ToolbarAction::Next => self.navigate_next(ctx),
            ToolbarAction::RotateLeft => self.rotate_ccw(),
            ToolbarAction::RotateRight => self.rotate_cw(),
            ToolbarAction::BeginCrop => self.begin_crop(),
            ToolbarAction::ResetCrop => self.reset_crop_selection(),
            ToolbarAction::SaveCrop => self.request_crop_overwrite(),
            ToolbarAction::SaveCropAs(format) => self.request_crop_save_as(format, ctx),
            ToolbarAction::CancelCrop => self.cancel_crop(),
            ToolbarAction::Convert(format) => self.start_conversion(format, ctx),
            ToolbarAction::Copy => self.start_copy_current_image(ctx),
            ToolbarAction::Delete => self.start_delete_current_image(ctx),
            ToolbarAction::SetWallpaper => self.start_wallpaper(ctx),
            ToolbarAction::FullScreen => self.toggle_fullscreen(ctx),
        }
    }
}

pub(super) fn group_separator(ui: &mut egui::Ui) {
    ui.add_space(GROUP_SPACING - ITEM_SPACING);
    tool_separator(ui);
    ui.add_space(GROUP_SPACING - ITEM_SPACING);
}

/// Drop-down of export formats under `button`; returns the format picked.
fn format_menu<const N: usize>(
    button: &egui::Response,
    id: &str,
    formats: [ExportImageFormat; N],
) -> Option<ExportImageFormat> {
    let mut picked = None;
    egui::Popup::menu(button)
        .id(egui::Id::new(id))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| {
            for format in formats {
                let label = super::DedicatedImageViewerApp::export_format_label(format);
                if ui.button(label).clicked() {
                    picked = Some(format);
                }
            }
        });
    picked
}
