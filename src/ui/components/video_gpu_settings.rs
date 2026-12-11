use crate::ui::components::mpv::video_gpu::VideoGpuPreference;
use crate::ui::components::settings_ui::{self, Group, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

fn label_key(preference: VideoGpuPreference) -> &'static str {
    match preference {
        VideoGpuPreference::HighPerformance => "settings.gpu_high_performance",
        VideoGpuPreference::LowPower => "settings.gpu_low_power",
        VideoGpuPreference::Automatic => "settings.gpu_automatic",
    }
}

/// GPU that mpv decodes and renders video on. Disabled with a single GPU,
/// where every option resolves to the same adapter. Returns true on change.
pub fn render_video_gpu_section(
    ui: &mut egui::Ui,
    preference: &mut VideoGpuPreference,
    single_adapter: bool,
) -> bool {
    let labels: Vec<String> = VideoGpuPreference::ALL
        .iter()
        .map(|&option| t!(label_key(option)).to_string())
        .collect();
    let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let selected = VideoGpuPreference::ALL
        .iter()
        .position(|&option| option == *preference)
        .unwrap_or_default();
    Group::new(&t!("settings.group_video")).show(ui, |card| {
        card.row(|ui| {
            SettingRow::new(&t!("settings.video_gpu_title"))
                .icon(SettingsIcon::Video)
                .description(&t!("settings.video_gpu_description"))
                .enabled(!single_adapter, &t!("settings.video_gpu_single_adapter"))
                .stacked(ui, |ui| {
                    let index = settings_ui::choice_list(ui, &label_refs, selected);
                    if let Some(index) = index {
                        *preference = VideoGpuPreference::ALL[index];
                    }
                    index.is_some()
                })
        })
    })
}
