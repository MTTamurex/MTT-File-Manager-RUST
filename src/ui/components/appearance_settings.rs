use crate::app::navigation_state::ThemeMode;
use crate::ui::components::settings_ui::{self, Group, SettingRow, SettingsIcon};
use crate::ui::interface_scale;
use eframe::egui;
use rust_i18n::t;

mod clipboard_highlights;
mod color_row;
mod date_age_colors;
mod drive_usage_colors;
mod file_type_colors;
mod folder_colors;
mod grid;
mod icon_pack_settings;
mod item_border_colors;
mod media_preview_settings;
mod window_effects;

pub(crate) use grid::grid_layout_choices;

pub fn render_appearance_page(ui: &mut egui::Ui, app: &mut crate::app::ImageViewerApp) -> bool {
    settings_ui::section_header(
        ui,
        &t!("settings.appearance"),
        &t!("settings.appearance_description"),
    );
    let changed = Group::new(&t!("settings.group_theme_text")).show(ui, |card| {
        let changed = card.row(|ui| render_theme_settings(ui, &mut app.theme_mode));
        window_effects::render(card, app);
        card.row(|ui| super::font_settings::render(ui, &app.app_state_db));
        changed
    });

    let previous_scale = app.interface_scale;
    render_interface_scale(ui, &mut app.interface_scale);
    if app.interface_scale != previous_scale {
        interface_scale::apply(ui.ctx(), app.interface_scale);
        app.save_preferences();
    }

    Group::new(&t!("settings.file_lists")).show(ui, |card| {
        card.row(|ui| {
            let changed = SettingRow::new(&t!("settings.alternating_row_colors"))
                .icon(SettingsIcon::List)
                .toggle(ui, &mut app.list_stripes_enabled);
            if changed {
                crate::ui::list_stripes::remember(ui.ctx(), app.list_stripes_enabled);
                app.save_preferences();
                app.save_preferences_async();
            }
        });
        media_preview_settings::render(card, app);
    });

    grid::render(ui, app);

    Group::new(&t!("settings.group_colors")).show(ui, |card| {
        card.row(|ui| item_border_colors::render(ui, app));
        card.row(|ui| clipboard_highlights::render(ui, app));
        card.row(|ui| date_age_colors::render(ui, app));
        card.row(|ui| file_type_colors::render(ui, app));
        card.row(|ui| folder_colors::render(ui, app));
        card.row(|ui| drive_usage_colors::render(ui, app));
    });

    Group::new(&t!("settings.group_icons")).show(ui, |card| {
        card.row(|ui| icon_pack_settings::render(ui, app));
    });
    changed
}

fn render_theme_settings(ui: &mut egui::Ui, theme_mode: &mut ThemeMode) -> bool {
    let modes: [(ThemeMode, &str); 7] = [
        (ThemeMode::Light, &t!("settings.theme_light")),
        (ThemeMode::Dark, &t!("settings.theme_dark")),
        (ThemeMode::DarkDeep, &t!("settings.theme_dark_deep")),
        (ThemeMode::GitHubDark, &t!("settings.theme_github_dark")),
        (ThemeMode::SoftGraphite, &t!("settings.theme_soft_graphite")),
        (ThemeMode::WarmIvory, &t!("settings.theme_warm_ivory")),
        (ThemeMode::System, &t!("settings.theme_system")),
    ];
    SettingRow::new(&t!("settings.themes"))
        .icon(SettingsIcon::Palette)
        .description(&t!("settings.theme_apply_immediately"))
        .stacked(ui, |ui| {
            let selected = modes
                .iter()
                .position(|(mode, _)| mode == theme_mode)
                .unwrap_or(0);
            let labels: Vec<&str> = modes.iter().map(|(_, name)| *name).collect();
            let index = settings_ui::choice_list(ui, &labels, selected);
            if let Some(index) = index {
                *theme_mode = modes[index].0;
            }
            index.is_some()
        })
}

fn render_interface_scale(ui: &mut egui::Ui, scale: &mut f32) {
    Group::new(&t!("settings.group_interface_scale")).show(ui, |card| {
        card.row(|ui| {
            SettingRow::new(&t!("settings.interface_scale"))
                .icon(SettingsIcon::ZoomIn)
                .stacked(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().slider_width =
                            (ui.available_width() - 60.0).clamp(60.0, 240.0);
                        let (_, percent) = interface_scale::slider(ui, scale);
                        ui.label(format!("{percent:.0}%"));
                    });
                });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::file_entry::ViewMode;
    use crate::ui::components::status_bar_size_controls;
    use egui::accesskit::{Action, ActionData, ActionRequest, NodeId, Role, TreeId};

    fn scale_control(output: egui::FullOutput) -> (NodeId, f64) {
        let title = t!("settings.interface_scale");
        let tree = output.platform_output.accesskit_update.unwrap();
        let (id, node) = tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::Slider && node.label() == Some(title.as_ref()))
            .expect("labeled interface scale slider");
        (*id, node.numeric_value().unwrap())
    }

    fn set_percent(target_node: NodeId, percent: f64) -> egui::Event {
        egui::Event::AccessKitActionRequest(ActionRequest {
            action: Action::SetValue,
            target_tree: TreeId::ROOT,
            target_node,
            data: Some(ActionData::NumericValue(percent)),
        })
    }

    #[test]
    fn appearance_and_status_bar_share_scale_without_rounding_on_open() {
        let ctx = settings_ui::context_with_icon_font();
        ctx.enable_accesskit();
        let frame = |scale: &mut f32, appearance: bool, events| {
            let mut button = egui::Pos2::ZERO;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                if appearance {
                    ui.set_width(280.0);
                    render_interface_scale(ui, scale);
                } else {
                    egui::Panel::bottom("status_bar")
                        .exact_size(24.0)
                        .show(ui, |ui| {
                            button = status_bar_size_controls::render(
                                ui,
                                ViewMode::Grid,
                                &mut 128.0,
                                scale,
                            )
                            .rect
                            .center();
                        });
                }
            });
            (output, button)
        };
        let mut scale = interface_scale::from_preference(Some("1.23"));
        let (settings, _) = scale_control(frame(&mut scale, true, vec![]).0);
        assert_eq!(scale, 1.23);
        frame(&mut scale, true, vec![set_percent(settings, 150.0)]);
        assert_eq!(scale, 1.5);

        let (_, button) = frame(&mut scale, false, vec![]);
        frame(&mut scale, false, vec![egui::Event::PointerMoved(button)]);
        let (status, value) = scale_control(frame(&mut scale, false, vec![]).0);
        assert_eq!(value, 150.0);
        frame(&mut scale, false, vec![set_percent(status, 175.0)]);
        assert_eq!(scale, 1.75);
        let (_, value) = scale_control(frame(&mut scale, true, vec![]).0);
        assert_eq!(value, 175.0);
    }
}
