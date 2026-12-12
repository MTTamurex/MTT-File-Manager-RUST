use crate::app::{
    command_palette::{catalog::Command, input_hints},
    shortcuts::{ShortcutBinding, ShortcutBindings},
};
use crate::ui::{
    components::{
        keycaps::Keycaps,
        settings_ui::{self, SettingsIcon},
    },
    theme::SettingsColors,
};
use eframe::egui;
use rust_i18n::t;
use std::borrow::Cow;

pub(super) fn parts(
    ui: &egui::Ui,
    binding: ShortcutBinding,
    color: egui::Color32,
) -> (Keycaps, Option<Cow<'static, str>>) {
    let (modifiers, trigger) = input_hints::binding_parts(binding);
    let scroll = binding.is_scroll();
    let keys = modifiers
        .into_iter()
        .flatten()
        .chain((!scroll).then_some(trigger.as_ref()));
    (Keycaps::new(ui, keys, color), scroll.then_some(trigger))
}

pub(super) fn render(
    ui: &mut egui::Ui,
    command: Command,
    bindings: &ShortcutBindings,
    colors: &SettingsColors,
) {
    let direct = command.binding(bindings);
    let extra = input_hints::extra_input(command, bindings);
    if direct.is_none() && extra.is_none() {
        return;
    }
    ui.separator();
    ui.strong(t!("command_palette.shortcuts"));
    if let Some(binding) = direct {
        binding_row(ui, binding, None, colors);
    }
    match extra {
        Some(input_hints::ExtraInput::Mouse(label)) => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                input_icon(ui, true, colors);
                ui.add(egui::Label::new(egui::RichText::new(label).color(colors.secondary)).wrap());
            });
        }
        Some(input_hints::ExtraInput::ViewCycle([next, previous])) => {
            for (action, binding) in [(Command::NextView, next), (Command::PreviousView, previous)]
            {
                binding_row(ui, binding, Some(&t!(action.label_key())), colors);
            }
        }
        None => {}
    }
}

fn binding_row(
    ui: &mut egui::Ui,
    binding: ShortcutBinding,
    label: Option<&str>,
    colors: &SettingsColors,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        input_icon(ui, binding.is_scroll(), colors);
        if let Some(label) = label {
            ui.label(egui::RichText::new(label).color(colors.secondary));
        }
        let (caps, gesture) = parts(ui, binding, colors.text);
        if caps.size.x <= ui.available_size_before_wrap().x {
            caps.show(ui, colors);
        } else {
            let (modifiers, trigger) = input_hints::binding_parts(binding);
            for key in modifiers
                .into_iter()
                .flatten()
                .chain((!binding.is_scroll()).then_some(trigger.as_ref()))
            {
                Keycaps::new(ui, [key], colors.text).show(ui, colors);
            }
        }
        if let Some(gesture) = gesture {
            ui.label(egui::RichText::new(gesture).color(colors.secondary));
        }
    });
}

fn input_icon(ui: &mut egui::Ui, mouse: bool, colors: &SettingsColors) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(17.0), egui::Sense::hover());
    let icon = if mouse {
        SettingsIcon::Mouse
    } else {
        SettingsIcon::Keyboard
    };
    settings_ui::paint_icon(ui.painter(), icon, rect.center(), 16.0, colors.secondary);
}
