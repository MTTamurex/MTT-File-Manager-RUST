use super::{icons, layout, list::Selected, shortcuts};
use crate::app::command_palette::input_hints;
use crate::app::shortcuts::ShortcutBindings;
use crate::ui::{
    components::settings_ui::{self, SettingsIcon},
    theme,
};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(
    ui: &mut egui::Ui,
    selected: Option<Selected>,
    bindings: &ShortcutBindings,
    selection_changed: bool,
) {
    let colors = theme::settings_colors(ui.ctx());
    let mut scroll = layout::scroll(ui, "details_scroll");
    if selection_changed {
        scroll = scroll.vertical_scroll_offset(0.0);
    }
    scroll.show(ui, |ui| {
        egui::Frame::new()
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 7.0;
                ui.label(
                    egui::RichText::new(t!("command_palette.command_details"))
                        .strong()
                        .color(colors.secondary),
                );
                let Some(selected) = selected else {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(t!("command_palette.no_selection_details"))
                                .color(colors.secondary),
                        )
                        .wrap(),
                    );
                    return;
                };
                let command = selected.command;
                ui.horizontal(|ui| {
                    let (tile, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(38.0), egui::Sense::hover());
                    ui.painter()
                        .rect_filled(tile, 7.0, settings_ui::accent_tint(ui.ctx()));
                    settings_ui::paint_icon(
                        ui.painter(),
                        icons::command_icon(command),
                        tile.center(),
                        26.0,
                        colors.accent,
                    );
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(t!(command.label_key()))
                                    .heading()
                                    .strong()
                                    .color(colors.text),
                            )
                            .wrap(),
                        );
                        ui.label(
                            egui::RichText::new(t!(command.category_key())).color(colors.secondary),
                        );
                    });
                });
                availability(ui, selected.reason, &colors);
                ui.separator();
                ui.strong(t!("command_palette.description"));
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(t!(command.help_key())).color(colors.text),
                    )
                    .wrap(),
                );
                shortcuts::render(ui, command, bindings, &colors);
                if let Some(usage) = input_hints::usage_help(command, bindings) {
                    ui.separator();
                    ui.strong(t!("command_palette.additional_information"));
                    ui.add(
                        egui::Label::new(egui::RichText::new(usage).color(colors.secondary)).wrap(),
                    );
                }
            });
    });
}

fn availability(ui: &mut egui::Ui, reason: Option<&str>, colors: &theme::SettingsColors) {
    let (icon, label, color) = if reason.is_some() {
        (
            SettingsIcon::Lock,
            t!("command_palette.unavailable_status"),
            colors.secondary,
        )
    } else {
        (
            SettingsIcon::CheckCircle,
            t!("command_palette.available_status"),
            colors.success,
        )
    };
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::hover());
        settings_ui::paint_icon(ui.painter(), icon, rect.center(), 15.0, color);
        ui.add(egui::Label::new(egui::RichText::new(label).color(color)).wrap());
    });
    if let Some(reason) = reason.filter(|reason| *reason != "command_palette.unavailable") {
        ui.add(egui::Label::new(egui::RichText::new(t!(reason)).color(colors.secondary)).wrap());
    }
}
