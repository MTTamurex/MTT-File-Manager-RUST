use crate::app::explorer_preferences::ExplorerPreferences;
use crate::app::navigation_state::QuickAccessPlacement;
use crate::app::ImageViewerApp;
use crate::ui::components::settings_ui::{self, Group, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

mod quick_sort;

pub struct GeneralSettingsOutput {
    pub language_changed: bool,
    pub startup_date_changed: bool,
    pub quick_access_changed: bool,
    pub recycle_bin_changed: bool,
    pub minimize_to_tray_changed: bool,
    pub default_file_manager_action: Option<bool>,
    pub win_e_action: Option<bool>,
}

pub fn render_general_settings_section(
    ui: &mut egui::Ui,
    app: &mut ImageViewerApp,
) -> GeneralSettingsOutput {
    settings_ui::section_header(
        ui,
        &t!("settings.general"),
        &t!("settings.general_description"),
    );

    let (language_changed, date_changed) =
        Group::new(&t!("settings.group_language_region")).show(ui, |card| {
            (
                card.row(super::language_settings::render_language_row),
                card.row(|ui| super::startup_date_settings::render_date_format_row(ui, app)),
            )
        });

    let startup_tabs_changed = Group::new(&t!("settings.group_startup_tabs")).show(ui, |card| {
        let startup = card.row(|ui| super::startup_date_settings::render_startup_row(ui, app));
        let prefs = &mut app.tab_preferences;
        let location = card.row(|ui| super::tab_settings::render_location_row(ui, prefs));
        let activate = card.row(|ui| super::tab_settings::render_activate_row(ui, prefs));
        let reuse = card.row(|ui| {
            SettingRow::new(&t!("settings.reuse_open_tabs"))
                .icon(SettingsIcon::Tabs)
                .description(&t!("settings.reuse_open_tabs_description"))
                .toggle(ui, &mut prefs.reuse_open_tabs)
        });
        app.reuse_open_tabs_dirty |= reuse;
        startup || location || activate || reuse
    });

    let mut quick_access_changed = false;
    let mut recycle_bin_changed = false;
    let mut minimize_to_tray_changed = false;
    Group::new(&t!("settings.group_window")).show(ui, |card| {
        quick_access_changed = card.row(|ui| render_quick_access_row(ui, app));
        recycle_bin_changed = card.row(|ui| {
            SettingRow::new(&t!("settings.show_recycle_bin"))
                .icon(SettingsIcon::RecycleBin)
                .toggle(ui, &mut app.show_recycle_bin)
        });
        card.row(|ui| {
            if render_command_bar_row(ui, &mut app.explorer_preferences) {
                ui.ctx().request_repaint();
                app.save_command_bar_preference();
            }
        });
        card.row(|ui| {
            let scope = crate::app::column_state::choices::scope(app);
            if quick_sort::render(ui, &mut app.quick_sort, &app.columns, scope) {
                app.columns.sync_quick_sort(&app.quick_sort.buttons);
                app.quick_sort_dirty = true;
                app.save_preferences();
                ui.ctx().request_repaint();
            }
        });
        minimize_to_tray_changed = card.row(|ui| {
            SettingRow::new(&t!("settings.minimize_to_tray"))
                .icon(SettingsIcon::Minimize)
                .toggle(ui, &mut app.minimize_to_tray)
        });
        card.row(|ui| {
            let changed = SettingRow::new(&t!("settings.always_on_top"))
                .icon(SettingsIcon::Pin)
                .toggle(ui, &mut app.always_on_top);
            if changed {
                crate::ui::always_on_top::apply(ui.ctx(), app.always_on_top);
                app.save_preferences();
                app.save_preferences_async();
            }
        });
        card.row(|ui| super::instance_settings::render(ui, app));
    });

    let default_file_manager =
        Group::new(&t!("settings.group_default_file_manager")).show(ui, |card| {
            super::default_file_manager_settings::render_default_file_manager_rows(
                card,
                app.default_file_manager_settings.status,
                app.default_file_manager_settings.result_receiver.is_some(),
            )
        });

    GeneralSettingsOutput {
        language_changed,
        startup_date_changed: date_changed || startup_tabs_changed,
        quick_access_changed,
        recycle_bin_changed,
        minimize_to_tray_changed,
        default_file_manager_action: default_file_manager.folder_action,
        win_e_action: default_file_manager.win_e_action,
    }
}

fn render_command_bar_row(ui: &mut egui::Ui, prefs: &mut ExplorerPreferences) -> bool {
    SettingRow::new(&t!("settings.hide_command_bar"))
        .icon(SettingsIcon::Eye)
        .toggle(ui, &mut prefs.hide_command_bar)
}

/// Quick Access switch, with its position chosen underneath.
fn render_quick_access_row(ui: &mut egui::Ui, app: &mut ImageViewerApp) -> bool {
    let title = t!("settings.show_quick_access_sidebar");
    let placements: [(QuickAccessPlacement, &str); 2] = [
        (
            QuickAccessPlacement::Sidebar,
            &t!("settings.quick_access_position_sidebar"),
        ),
        (
            QuickAccessPlacement::Horizontal,
            &t!("settings.quick_access_position_horizontal"),
        ),
    ];
    let (toggled, placed) = SettingRow::new(&title)
        .icon(SettingsIcon::Sidebar)
        .show_with_body(
            ui,
            |ui| settings_ui::toggle_switch(ui, &mut app.show_quick_access, &title).changed(),
            |ui| {
                settings_ui::hint(ui, &t!("settings.quick_access_position"));
                let selected = placements
                    .iter()
                    .position(|(placement, _)| *placement == app.quick_access_placement)
                    .unwrap_or(0);
                let labels: Vec<&str> = placements.iter().map(|(_, label)| *label).collect();
                let index = settings_ui::segmented_choice(ui, &labels, selected)?;
                app.quick_access_placement = placements[index].0;
                Some(())
            },
        );
    toggled || placed.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_press_and_tab_in_one_frame_toggle_only_the_intended_setting() {
        let press = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        for key in [egui::Key::Space, egui::Key::Enter] {
            for tab_first in [false, true] {
                let ctx = settings_ui::context_with_icon_font();
                let mut previous = false;
                let mut prefs = ExplorerPreferences::default();
                let mut events = vec![press(egui::Key::Tab), press(key)];
                if !tab_first {
                    events.reverse();
                }
                for input in [vec![], events] {
                    let initial = input.is_empty();
                    let raw = egui::RawInput {
                        events: input,
                        ..Default::default()
                    };
                    let _ = ctx.run_ui(raw, |ui| {
                        ui.set_width(480.0);
                        let first = settings_ui::toggle_switch(ui, &mut previous, "Previous");
                        if initial {
                            first.request_focus();
                        }
                        render_command_bar_row(ui, &mut prefs);
                    });
                }
                assert_eq!(
                    (previous, prefs.hide_command_bar),
                    (!tab_first, tab_first),
                    "{key:?}, Tab first: {tab_first}"
                );
            }
        }
    }

    #[test]
    fn holding_the_activation_key_changes_command_bar_visibility_only_once() {
        let ctx = settings_ui::context_with_icon_font();
        let mut prefs = ExplorerPreferences::default();
        let key_event = |key, pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false, // egui derives repeats from the held keys across frames.
            modifiers: egui::Modifiers::NONE,
        };
        let mut frame = |events| {
            let mut changed = false;
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                ui.set_width(480.0);
                changed |= render_command_bar_row(ui, &mut prefs);
            });
            (changed, prefs.hide_command_bar)
        };
        // Moving focus to the switch while Space is held must not activate it.
        let space = key_event(egui::Key::Space, true);
        frame(vec![space.clone()]);
        let tab = key_event(egui::Key::Tab, true);
        assert_eq!(frame(vec![tab, space]), (false, false));
        frame(vec![
            key_event(egui::Key::Tab, false),
            key_event(egui::Key::Space, false),
        ]);
        for (key, hidden) in [(egui::Key::Space, true), (egui::Key::Enter, false)] {
            assert_eq!(frame(vec![key_event(key, true)]), (true, hidden));
            assert_eq!(frame(vec![key_event(key, true)]), (false, hidden));
            assert_eq!(frame(vec![key_event(key, false)]), (false, hidden));
        }
    }

    #[test]
    fn command_bar_switch_uses_its_current_bounds_and_the_pointer_release_position() {
        let ctx = settings_ui::context_with_icon_font();
        let mut prefs = ExplorerPreferences::default();
        let mut frame = |width, events| {
            let mut changed = false;
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                ui.set_width(width);
                changed |= render_command_bar_row(ui, &mut prefs);
            });
            let announced = output.platform_output.events.iter().any(|event| {
                matches!(event, egui::output::OutputEvent::Clicked(info)
                    if info.label.as_deref() == Some(t!("settings.hide_command_bar").as_ref()))
            });
            assert_eq!(announced, changed);
            (changed, prefs.hide_command_bar)
        };
        frame(480.0, vec![]);
        let switch = ctx.interactive_rects_last_pass()[0];
        let pos = switch.center();
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let start = switch.left_center() - egui::vec2(1.0, 0.0);
        let end = switch.left_center() + egui::vec2(1.0, 0.0);
        for same_frame in [true, false] {
            let mut events = vec![egui::Event::PointerMoved(start), button(start, true)];
            if !same_frame {
                frame(480.0, std::mem::take(&mut events));
            }
            events.extend([egui::Event::PointerMoved(end), button(end, false)]);
            assert_eq!(
                frame(480.0, events),
                (false, false),
                "same frame: {same_frame}"
            );
        }
        let press = || vec![egui::Event::PointerMoved(pos), button(pos, true)];
        frame(480.0, press());
        assert_eq!(frame(360.0, vec![button(pos, false)]), (false, false));

        frame(480.0, vec![]);
        frame(480.0, press());
        let moved = egui::Event::PointerMoved(egui::Pos2::ZERO);
        assert_eq!(frame(480.0, vec![button(pos, false), moved]), (true, true));
        assert_eq!(
            frame(480.0, vec![button(pos, true), button(pos, false)]),
            (true, false)
        );
    }

    #[test]
    fn command_bar_switch_hides_and_restores_without_changing_other_preferences() {
        let ctx = settings_ui::context_with_icon_font();
        ctx.enable_accesskit();
        let mut prefs = ExplorerPreferences::default();
        let frame = |prefs: &mut ExplorerPreferences, events| {
            let mut changed = false;
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                ui.set_width(480.0);
                changed |= render_command_bar_row(ui, prefs);
            });
            (output, changed)
        };
        let (output, changed) = frame(&mut prefs, vec![]);
        assert!(!changed);
        let tree = output.platform_output.accesskit_update.unwrap();
        let label = t!("settings.hide_command_bar");
        let (id, node) = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == egui::accesskit::Role::CheckBox
                    && node.label() == Some(label.as_ref())
            })
            .expect("command bar switch");
        let bounds = node.bounds().unwrap();
        let pos = egui::pos2(
            bounds.x0.midpoint(bounds.x1) as f32,
            bounds.y0.midpoint(bounds.y1) as f32,
        );
        for hidden in [true, false] {
            for pressed in [true, false] {
                let click = egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                let (_, changed) = frame(&mut prefs, vec![egui::Event::PointerMoved(pos), click]);
                assert_eq!(changed, !pressed);
            }
            assert_eq!(prefs.hide_command_bar, hidden);
        }
        for hidden in [true, false] {
            let click = egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: *id,
                data: None,
            });
            let (_, changed) = frame(&mut prefs, vec![click]);
            assert!(changed);
            assert_eq!(prefs.hide_command_bar, hidden);
        }
        assert_eq!(prefs, ExplorerPreferences::default());
    }

    #[test]
    fn a_modal_blocks_accessible_clicks_on_the_command_bar_switch() {
        let ctx = settings_ui::context_with_icon_font();
        ctx.enable_accesskit();
        let mut prefs = ExplorerPreferences::default();
        let mut frame = |modal, events| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                ui.set_width(480.0);
                render_command_bar_row(ui, &mut prefs);
                if modal {
                    egui::Modal::new(egui::Id::new("child")).show(ui.ctx(), |ui| {
                        ui.label("Dialog");
                    });
                }
            });
            let node = output
                .platform_output
                .accesskit_update
                .unwrap()
                .nodes
                .into_iter()
                .find(|(_, node)| node.role() == egui::accesskit::Role::CheckBox)
                .unwrap();
            (node, prefs.hide_command_bar)
        };
        let ((id, _), _) = frame(false, vec![]);
        let click = egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: id,
            data: None,
        });
        frame(true, vec![]);
        let ((_, covered), hidden) = frame(true, vec![click.clone()]);
        assert!(!hidden);
        assert!(covered.is_disabled());
        frame(false, vec![]);
        let ((_, enabled), hidden) = frame(false, vec![click]);
        assert!(hidden);
        assert!(!enabled.is_disabled());
    }
}
