use super::{highlight, icons, shortcuts, tooltip};
use crate::app::{
    command_palette::{input_hints, search::SearchEntry},
    shortcuts::ShortcutBindings,
};
use crate::ui::{
    components::settings_ui::{self, SettingsIcon},
    theme::{self, SettingsColors},
};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(
    ui: &mut egui::Ui,
    entry: &SearchEntry,
    bindings: &ShortcutBindings,
    query: &str,
    selected: bool,
    reason: Option<&str>,
) -> egui::Response {
    let enabled = reason.is_none();
    let height = (ui.text_style_height(&egui::TextStyle::Body) + 12.0).max(32.0);
    let size = egui::vec2(ui.available_width(), height);
    let id = ui.make_persistent_id(("command", entry.command));
    let (rect, response) = ui
        .add_enabled_ui(enabled, |ui| {
            let (_, rect) = ui.allocate_space(size);
            (rect, ui.interact(rect, id, egui::Sense::click()))
        })
        .inner;
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let colors = theme::settings_colors(ui.ctx());
    if selected {
        ui.painter()
            .rect_filled(rect, 5.0, theme::selection_color(ui.ctx()));
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, 5.0, settings_ui::hover_fill(ui.ctx()));
    }
    if response.has_focus() {
        settings_ui::paint_focus_outline(ui, rect, 5.0);
    }
    let text = match (enabled, selected) {
        (false, true) => colors
            .secondary
            .lerp_to_gamma(theme::selection_text_color(ui.ctx()), 0.3),
        (false, false) => colors.secondary,
        (true, true) => theme::selection_text_color(ui.ctx()),
        (true, false) => colors.text,
    };
    let center = rect.center().y;
    settings_ui::paint_icon(
        ui.painter(),
        icons::command_icon(entry.command),
        egui::pos2(rect.left() + 16.0, center),
        16.0,
        text,
    );
    let label_left = rect.left() + 32.0;
    let mut right = rect.right() - 8.0;
    if !enabled {
        settings_ui::paint_icon(
            ui.painter(),
            SettingsIcon::Lock,
            egui::pos2(right - 7.0, center),
            14.0,
            text,
        );
        right -= 20.0;
    }
    let shortcut_width = ((right - label_left) * 0.48).max(0.0);
    let extra = input_hints::extra_input(entry.command, bindings);
    let binding = entry.command.binding(bindings);
    let key_color = if enabled {
        colors.text.lerp_to_gamma(colors.secondary, 0.65)
    } else {
        colors.secondary
    };
    let (direct, gesture) = binding
        .map(|binding| shortcuts::parts(ui, binding, key_color))
        .unzip();
    let gesture = gesture.flatten();
    let extra_label = extra
        .as_ref()
        .filter(|_| binding.is_none())
        .map(input_hints::ExtraInput::label);
    let indicator = match &extra {
        Some(input_hints::ExtraInput::ViewCycle(_)) => Some(SettingsIcon::Refresh),
        Some(input_hints::ExtraInput::Mouse(_)) => Some(SettingsIcon::Mouse),
        None => gesture.as_ref().map(|_| SettingsIcon::Mouse),
    };
    let used = paint_inputs(
        ui,
        &colors,
        egui::pos2(right, center),
        shortcut_width,
        direct.as_ref(),
        gesture.as_deref().or(extra_label.as_deref()),
        indicator,
    );
    let mut job = highlight::label_job(
        &entry.label,
        query,
        egui::TextStyle::Body.resolve(ui.style()),
        text,
        if enabled && !selected {
            colors.accent
        } else {
            text
        },
    );
    job.wrap =
        egui::text::TextWrapping::truncate_at_width((right - used - label_left - 4.0).max(1.0));
    let label = ui.painter().layout_job(job);
    let elided = label.elided;
    ui.painter().galley(
        egui::pos2(label_left, center - label.size().y / 2.0),
        label,
        text,
    );
    response.widget_info(|| {
        let label = if entry.inputs.is_empty() {
            entry.label.clone()
        } else {
            format!("{} · {}", entry.label, entry.inputs)
        };
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, enabled, selected, label)
    });
    let caps_elided = direct
        .as_ref()
        .is_some_and(|caps| caps.size.x > shortcut_width);
    let has_hint = elided || extra.is_some() || gesture.is_some() || caps_elided;
    if let Some(reason) = reason {
        if selected {
            let reason = t!(reason);
            let hint = if has_hint {
                format!("{reason}\n\n{}", entry_hint(entry))
            } else {
                reason.into_owned()
            };
            tooltip::show(&response, &hint);
        }
    } else if has_hint {
        return response.on_hover_text(entry_hint(entry));
    }
    response
}

fn entry_hint(entry: &SearchEntry) -> String {
    if entry.inputs.is_empty() {
        entry.label.clone()
    } else {
        format!("{}\n{}", entry.label, entry.inputs)
    }
}

fn paint_inputs(
    ui: &egui::Ui,
    colors: &SettingsColors,
    end: egui::Pos2,
    max_width: f32,
    caps: Option<&crate::ui::components::keycaps::Keycaps>,
    trailing: Option<&str>,
    indicator: Option<SettingsIcon>,
) -> f32 {
    let label = trailing.map(|label| {
        let mut font = egui::TextStyle::Body.resolve(ui.style());
        font.size *= 0.9;
        ui.painter()
            .layout_no_wrap(label.to_owned(), font, colors.secondary)
    });
    let cap_width = caps.map_or(0.0, |caps| caps.size.x);
    let label_width = label.as_ref().map_or(0.0, |text| text.size().x);
    let gap = if cap_width > 0.0 && label_width > 0.0 {
        4.0
    } else {
        0.0
    };
    let fits = cap_width + label_width + gap <= max_width;
    let indicator = indicator.or((!fits).then_some(SettingsIcon::Keyboard));
    let mut right = end.x;
    let remaining = if fits {
        max_width - cap_width - label_width - gap
    } else {
        max_width
    };
    if let Some(icon) = indicator.filter(|_| remaining >= 20.0) {
        right -= 20.0;
        settings_ui::paint_icon(
            ui.painter(),
            icon,
            egui::pos2(right + 12.0, end.y),
            14.0,
            colors.secondary,
        );
    }
    // A shortcut can be condensed to an indicator, but never shown without
    // its modifiers (for example, "Wheel ↓" in place of Ctrl+Wheel ↓).
    if fits {
        if let Some(galley) = label {
            right -= label_width;
            ui.painter().galley(
                egui::pos2(right, end.y - galley.size().y / 2.0),
                galley,
                colors.secondary,
            );
        }
        if let Some(caps) = caps {
            right -= cap_width + gap;
            caps.paint(
                ui.painter(),
                egui::pos2(right, end.y - caps.size.y / 2.0),
                colors,
            );
        }
    }
    end.x - right
}
