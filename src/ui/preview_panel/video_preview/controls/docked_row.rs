//! Buttons of the player docked in the details panel, drawn with the panel's
//! icon buttons and icon pack: play/pause, mute and volume on the left, the
//! time and "open in a window" on the right.

use super::layout::{docked_controls_need_time_row, docked_volume_slider_width};
use super::ControlAction;
use crate::ui::components::settings_ui::{SettingsIcon, ToolButton};
use crate::ui::components::MediaPreview;
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

const TIME_SIZE: f32 = 12.0;

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    ui: &mut egui::Ui,
    preview: &mut MediaPreview,
    full_width: f32,
    is_playing: bool,
    current_time: f64,
    duration: f64,
    volume: f32,
    is_muted: bool,
) -> Option<ControlAction> {
    let secondary = theme::secondary_text_color(ui.ctx());
    let time_text = super::format_time_display(current_time, duration);
    let time_width = ui
        .painter()
        .layout_no_wrap(
            time_text.clone(),
            egui::FontId::proportional(TIME_SIZE),
            secondary,
        )
        .size()
        .x;
    let spacing = ui.spacing().item_spacing.x;
    let separate_time = docked_controls_need_time_row(full_width, spacing, time_width);
    let time_label = egui::RichText::new(time_text)
        .size(TIME_SIZE)
        .color(secondary);

    let mut action = None;
    ui.horizontal(|ui| {
        let (icon, tooltip) = if is_playing {
            (SettingsIcon::Pause, t!("video.pause"))
        } else {
            (SettingsIcon::Play, t!("video.play"))
        };
        if ToolButton::new(icon, &tooltip).show(ui).clicked() {
            preview.toggle_play();
        }

        let (icon, tooltip) = if is_muted {
            (SettingsIcon::VolumeMute, t!("video.unmute"))
        } else {
            (SettingsIcon::VolumeHigh, t!("video.mute_btn"))
        };
        if ToolButton::new(icon, &tooltip).show(ui).clicked() {
            // SAFETY: Wrap in catch_unwind to prevent crash from FFI/panic
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                preview.toggle_mute();
            }));
        }

        let mut vol = volume;
        ui.spacing_mut().slider_width = docked_volume_slider_width(full_width, spacing);
        ui.visuals_mut().selection.bg_fill = theme::accent_color(ui.ctx());
        if ui
            .add(egui::Slider::new(&mut vol, 0.0..=1.0).show_value(false))
            .changed()
        {
            // SAFETY: Wrap in catch_unwind to prevent crash from FFI/panic
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                preview.set_volume(vol);
            }));
            action = Some(ControlAction::VolumeChanged(vol));
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ToolButton::new(SettingsIcon::ExternalLink, &t!("video.detach"))
                .show(ui)
                .clicked()
            {
                action = Some(ControlAction::DetachRequested);
            }
            if !separate_time {
                ui.label(time_label.clone());
            }
        });
    });
    if separate_time {
        ui.label(time_label);
    }
    action
}
