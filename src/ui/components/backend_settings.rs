use crate::ui::components::settings_ui::{self, Badge, Group, SettingRow, SettingsIcon};
use crate::ui::theme;
use eframe::egui::{self, RichText};
use rust_i18n::t;

/// `None` labels are translated.
const BACKENDS: &[(&str, Option<&str>)] = &[
    ("auto", None),
    ("vulkan", Some("Vulkan")),
    ("glow", Some("OpenGL (fallback)")),
];

/// Read-only facts about the renderer this process is running with.
pub struct ActiveGraphics<'a> {
    pub backend: &'a str,
    pub device: &'a str,
}

pub fn render_backend_settings_section(
    ui: &mut egui::Ui,
    active: ActiveGraphics<'_>,
    gpu_backend_preference: &mut String,
    scroll_interpolation_enabled: &mut bool,
) -> (bool, bool) {
    let ActiveGraphics {
        backend: active_backend,
        device: active_gpu_device,
    } = active;
    settings_ui::section_header(
        ui,
        &t!("settings.graphics"),
        &t!("settings.graphics_description"),
    );
    Group::new(&t!("settings.group_rendering")).show(ui, |card| {
        let backend_changed = card.row(|ui| {
            SettingRow::new(&t!("settings.backend_title"))
                .icon(SettingsIcon::Display)
                .badge(Badge::RequiresRestart)
                .description(&t!("settings.backend_description"))
                .stacked(ui, |ui| {
                    let changed = render_backend_choice(ui, gpu_backend_preference);
                    ui.add_space(4.0);
                    active_fact(
                        ui,
                        &t!("settings.backend_active"),
                        active_backend_label(active_backend),
                    );
                    let device = if active_gpu_device.is_empty() {
                        t!("settings.gpu_active_unknown").to_string()
                    } else {
                        active_gpu_device.to_string()
                    };
                    active_fact(ui, &t!("settings.gpu_active"), &device);
                    changed
                })
        });
        let interpolation_changed = card.row(|ui| {
            SettingRow::new(&t!("settings.graphics_interpolation"))
                .icon(SettingsIcon::List)
                .description(&t!("settings.graphics_interpolation_description"))
                .warning(&t!("settings.graphics_interpolation_opengl_warning"))
                .toggle(ui, scroll_interpolation_enabled)
        });
        (backend_changed, interpolation_changed)
    })
}

fn render_backend_choice(ui: &mut egui::Ui, gpu_backend_preference: &mut String) -> bool {
    let selected = BACKENDS
        .iter()
        .position(|&(value, _)| value == gpu_backend_preference.as_str())
        .unwrap_or(0);
    let labels: Vec<String> = BACKENDS
        .iter()
        .map(|&(_, display_name)| {
            display_name.map_or_else(
                || t!("settings.backend_automatic").to_string(),
                str::to_owned,
            )
        })
        .collect();
    let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let Some(idx) = settings_ui::choice_list(ui, &label_refs, selected) else {
        return false;
    };
    *gpu_backend_preference = BACKENDS[idx].0.to_string();
    true
}

fn active_backend_label(active_backend: &str) -> &str {
    if active_backend.eq_ignore_ascii_case("dx12") {
        "DirectX 12"
    } else if active_backend.eq_ignore_ascii_case("glow") {
        "OpenGL"
    } else {
        active_backend
    }
}

/// "Label: value" line describing the renderer in use.
fn active_fact(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal_wrapped(|ui| {
        settings_ui::hint(ui, label);
        ui.label(
            RichText::new(value)
                .strong()
                .color(theme::settings_colors(ui.ctx()).accent),
        );
    });
}
