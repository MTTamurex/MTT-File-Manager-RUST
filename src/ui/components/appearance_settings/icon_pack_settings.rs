//! Icon pack choice, with the selected pack's weight and areas nested below it.

use crate::domain::icon_area::{IconArea, IconAreas};
use crate::domain::icon_pack::{IconPack, IconWeight};
use crate::ui::components::settings_ui::{self, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(ui: &mut egui::Ui, app: &mut crate::app::ImageViewerApp) {
    SettingRow::new(&t!("settings.icon_pack"))
        .icon(SettingsIcon::Grid)
        .stacked(ui, |ui| render_packs(ui, app));
}

fn render_packs(ui: &mut egui::Ui, app: &mut crate::app::ImageViewerApp) {
    let labels = [
        t!("settings.icon_pack_windows"),
        t!("settings.icon_pack_lucide"),
        t!("settings.icon_pack_phosphor"),
        t!("settings.icon_pack_fluent"),
        t!("settings.icon_pack_tabler"),
        t!("settings.icon_pack_solar"),
    ];
    let labels: Vec<&str> = labels.iter().map(|label| label.as_ref()).collect();
    let selected = IconPack::ALL
        .iter()
        .position(|value| *value == app.icon_pack)
        .unwrap_or(0);

    let pack = app.icon_pack;
    let mut options_changed = false;
    let clicked = settings_ui::choice_list_with_details(ui, &labels, selected, |ui| {
        if pack.is_custom() {
            options_changed =
                render_pack_options(ui, pack, &mut app.icon_weight, &mut app.icon_areas);
        }
    });
    if let Some(index) = clicked {
        app.icon_pack = IconPack::ALL[index];
    }
    if clicked.is_some() || options_changed {
        app.apply_icon_pack(ui.ctx());
        app.save_preferences();
        app.save_preferences_async();
    }
}

/// Weight and areas of the selected pack, indented under its row.
fn render_pack_options(
    ui: &mut egui::Ui,
    pack: IconPack,
    weight: &mut IconWeight,
    areas: &mut IconAreas,
) -> bool {
    const INDENT: f32 = 24.0;
    let mut changed = false;
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(INDENT);
        ui.vertical(|ui| {
            settings_ui::sub_header(ui, &t!("settings.icon_weight"));
            ui.add_space(4.0);
            changed |= render_weight(ui, pack, weight);
            ui.add_space(12.0);
            settings_ui::sub_header(ui, &t!("settings.icon_areas"));
            ui.add_space(4.0);
            for area in IconArea::ALL {
                let mut enabled = areas.contains(area);
                if settings_ui::toggle_row(ui, &area_label(area), &mut enabled) {
                    areas.set(area, enabled);
                    changed = true;
                }
            }
        });
    });
    ui.add_space(4.0);
    changed
}

fn render_weight(ui: &mut egui::Ui, pack: IconPack, weight: &mut IconWeight) -> bool {
    let weights = pack.weights();
    let labels: Vec<_> = weights
        .iter()
        .map(|value| match value {
            IconWeight::Thin => t!("settings.icon_weight_thin"),
            IconWeight::Medium => t!("settings.icon_weight_medium"),
            IconWeight::Regular => t!("settings.icon_weight_regular"),
        })
        .collect();
    let labels: Vec<&str> = labels.iter().map(|label| label.as_ref()).collect();
    // A weight the pack lacks (Thin in Fluent) draws as Medium.
    let shown = pack.drawn_weight(*weight);
    let selected = weights
        .iter()
        .position(|value| *value == shown)
        .unwrap_or(0);
    let Some(index) = settings_ui::segmented_choice(ui, &labels, selected) else {
        return false;
    };
    let changed = weights[index] != *weight;
    *weight = weights[index];
    changed
}

fn area_label(area: IconArea) -> std::borrow::Cow<'static, str> {
    match area {
        IconArea::Files => t!("settings.icon_area_files"),
        IconArea::Folders => t!("settings.icon_area_folders"),
        IconArea::ListPlaces => t!("settings.icon_area_list_places"),
        IconArea::Buttons => t!("settings.icon_area_buttons"),
        IconArea::Symbols => t!("settings.icon_area_symbols"),
        IconArea::Tray => t!("settings.icon_area_tray"),
    }
}
