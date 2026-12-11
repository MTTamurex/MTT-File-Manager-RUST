use crate::ui::components::settings_ui::{self, SettingRow, SettingsIcon};
use crate::ui::file_type_colors::{self, CATEGORIES};
use eframe::egui;
use rust_i18n::t;

const EXTENSIONS_WIDTH: f32 = 320.0;

pub(super) fn render(ui: &mut egui::Ui, app: &mut crate::app::ImageViewerApp) {
    let preferences = &mut app.file_type_colors;
    let previous = preferences.clone();
    // Typing only marks preferences dirty (flushed at most once a second);
    // discrete changes are written right away.
    let mut enabled = preferences.enabled;
    let mut save_now = false;
    let (toggled, ()) = SettingRow::new(&t!("settings.file_type_colors"))
        .icon(SettingsIcon::File)
        .toggle_with_body(ui, &mut enabled, |ui, enabled| {
            ui.add_enabled_ui(enabled, |ui| {
                for category in CATEGORIES {
                    let color = preferences.color(category, ui.visuals().dark_mode);
                    let mut rgb = [color.r(), color.g(), color.b()];
                    ui.horizontal(|ui| {
                        let label = crate::ui::disk_analysis::category_label(category);
                        if super::color_row::label_and_color_button(ui, &label, &mut rgb) {
                            preferences.set_color(category, rgb);
                            save_now = true;
                        }
                        // The typed text is kept while editing; otherwise it shows
                        // the normalized list.
                        let buffer_id = egui::Id::new(("file_type_extensions", category.index()));
                        let mut text = ui
                            .data(|data| data.get_temp::<String>(buffer_id))
                            .unwrap_or_else(|| {
                                file_type_colors::format_extensions(
                                    &preferences.extensions(category),
                                )
                            });
                        let response = settings_ui::text_edit(ui, EXTENSIONS_WIDTH, &mut text);
                        if response.changed() {
                            preferences.set_extensions(
                                category,
                                file_type_colors::parse_extensions(&text),
                            );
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
        });
    preferences.enabled = enabled;
    save_now |= toggled;
    if previous == *preferences {
        return;
    }
    file_type_colors::remember(ui.ctx(), preferences);
    app.save_preferences();
    if save_now {
        app.save_preferences_async();
    }
}
