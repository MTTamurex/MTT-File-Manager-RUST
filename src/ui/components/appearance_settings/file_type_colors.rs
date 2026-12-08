use crate::ui::components::settings_ui;
use crate::ui::file_type_colors::{self, CATEGORIES};
use eframe::egui;
use rust_i18n::t;

const LABEL_WIDTH: f32 = 150.0;
const EXTENSIONS_WIDTH: f32 = 320.0;

pub(super) fn render(ui: &mut egui::Ui, app: &mut crate::app::ImageViewerApp) {
    let preferences = &mut app.file_type_colors;
    let previous = preferences.clone();
    // Typing only marks preferences dirty (flushed at most once a second);
    // discrete changes are written right away.
    let mut save_now = settings_ui::toggle_row(
        ui,
        &t!("settings.file_type_colors"),
        &mut preferences.enabled,
    );
    ui.add_enabled_ui(preferences.enabled, |ui| {
        for category in CATEGORIES {
            let color = preferences.color(category, ui.visuals().dark_mode);
            let mut rgb = [color.r(), color.g(), color.b()];
            ui.horizontal(|ui| {
                // Left-aligned label padded to a fixed column so the color
                // buttons line up.
                let label = ui.label(crate::ui::disk_analysis::category_label(category));
                ui.add_space((LABEL_WIDTH - label.rect.width()).max(0.0));
                if ui.color_edit_button_srgb(&mut rgb).changed() {
                    preferences.set_color(category, rgb);
                    save_now = true;
                }
                // The typed text is kept while editing; otherwise it shows
                // the normalized list.
                let buffer_id = egui::Id::new(("file_type_extensions", category.index()));
                let mut text = ui
                    .data(|data| data.get_temp::<String>(buffer_id))
                    .unwrap_or_else(|| {
                        file_type_colors::format_extensions(&preferences.extensions(category))
                    });
                let response = settings_ui::text_edit(ui, EXTENSIONS_WIDTH, &mut text);
                if response.changed() {
                    preferences.set_extensions(category, file_type_colors::parse_extensions(&text));
                }
                if response.has_focus() {
                    ui.data_mut(|data| data.insert_temp(buffer_id, text));
                } else {
                    ui.data_mut(|data| data.remove_temp::<String>(buffer_id));
                }
                if preferences.category(category).is_customized()
                    && ui
                        .button(t!("settings.file_type_restore_default").as_ref())
                        .clicked()
                {
                    preferences.restore_default(category);
                    save_now = true;
                }
            });
        }
        if preferences.has_customizations()
            && ui
                .button(t!("settings.file_type_restore_all_defaults").as_ref())
                .clicked()
        {
            preferences.restore_all_defaults();
            save_now = true;
        }
    });
    if previous == *preferences {
        return;
    }
    file_type_colors::remember(ui.ctx(), preferences);
    app.save_preferences();
    if save_now {
        app.save_preferences_async();
    }
}
