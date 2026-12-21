use crate::app::ImageViewerApp;
use crate::ui::components::settings_ui::{self, Group, SettingRow, SettingsIcon};
use crate::ui::theme;
use eframe::egui::{self, RichText};
use rust_i18n::t;

pub(crate) fn settings(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    Group::new(&t!("updates.title"))
        .description(&t!("updates.description"))
        .show(ui, |card| {
            card.row(|ui| {
                let previous = app.updates.check_on_startup;
                let changed = SettingRow::new(&t!("updates.check_startup"))
                    .icon(SettingsIcon::Play)
                    .toggle(ui, &mut app.updates.check_on_startup);
                let value = if app.updates.check_on_startup {
                    "true"
                } else {
                    "false"
                };
                if changed
                    && app
                        .app_state_db
                        .set_preference("updates_check_on_startup", value)
                        .is_err()
                {
                    app.updates.check_on_startup = previous;
                    app.updates.error = Some(t!("updates.save_failed").to_string());
                }
            });
            card.row(|ui| {
                let checking = app.updates.checking;
                let has_release = app.updates.release.is_some();
                let ((check, details), ()) = SettingRow::new(&t!("updates.check"))
                    .icon(SettingsIcon::Refresh)
                    .description(&t!("updates.permission_notice"))
                    .show_with_body(
                        ui,
                        |ui| {
                            let details = has_release && ui.button(t!("updates.details")).clicked();
                            let check = ui
                                .add_enabled(!checking, egui::Button::new(t!("updates.check")))
                                .clicked();
                            (check, details)
                        },
                        |ui| status(ui, app),
                    );
                if check {
                    app.updates.check(ui.ctx());
                }
                if details {
                    app.updates.show_dialog = true;
                }
            });
        });
}

fn status(ui: &mut egui::Ui, app: &ImageViewerApp) {
    if app.updates.checking {
        ui.label(t!("updates.checking"));
    } else if app.updates.up_to_date {
        ui.label(t!("updates.current"));
    }
    if let Some(error) = &app.updates.error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
}

pub(crate) fn dialog(ctx: &egui::Context, app: &mut ImageViewerApp) {
    if !app.updates.show_dialog {
        return;
    }
    egui::Window::new(t!("updates.title"))
        .frame(crate::ui::theme::effects::window_frame(ctx))
        .id(egui::Id::new("update_dialog"))
        .collapsible(false)
        .default_width(640.0)
        .max_size((ctx.viewport_rect().size() - egui::vec2(32.0, 32.0)).max(egui::vec2(1.0, 1.0)))
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(10.0, 12.0);
            ui.spacing_mut().button_padding = egui::vec2(14.0, 7.0);
            if let Some(release) = &app.updates.release {
                ui.label(
                    RichText::new(t!(
                        "updates.available",
                        version = release.version.to_string()
                    ))
                    .strong(),
                );
                let notes_height = (ctx.viewport_rect().height() * 0.45).clamp(80.0, 360.0);
                settings_ui::card_frame(ui.ctx()).show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt(("release_notes", release.version.to_string()))
                        .max_height(notes_height)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            crate::ui::components::release_notes::show(
                                ui,
                                &mut app.updates.notes_cache,
                                &release.notes,
                            );
                        });
                });
            }
            ui.separator();
            ui.label(
                RichText::new(t!("updates.permission_notice"))
                    .small()
                    .color(theme::secondary_text_color(ui.ctx())),
            );
            status(ui, app);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        app.updates.release.is_some() && !app.updates.checking,
                        egui::Button::new(t!("updates.download")),
                    )
                    .clicked()
                {
                    app.updates.open_release(ctx);
                }
                if ui.button(t!("updates.later")).clicked() {
                    app.updates.postpone();
                }
            });
        });
}
