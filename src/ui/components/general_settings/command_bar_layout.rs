use crate::app::explorer_preferences::CommandBarLayout;
use crate::app::ImageViewerApp;
use crate::ui::components::settings_ui::{self, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    if let Some(layout) = choice(ui, app.explorer_preferences.command_bar_layout) {
        app.explorer_preferences.command_bar_layout = layout;
        app.save_command_bar_layout();
        ui.ctx().request_repaint();
    }
}

fn choice(ui: &mut egui::Ui, current: CommandBarLayout) -> Option<CommandBarLayout> {
    SettingRow::new(&t!("settings.command_bar_layout"))
        .icon(SettingsIcon::Layers)
        .description(&t!("settings.command_bar_layout_description"))
        .stacked(ui, |ui| {
            let labels: [&str; 2] = [
                &t!("settings.command_bar_traditional"),
                &t!("settings.command_bar_integrated"),
            ];
            let selected = usize::from(current == CommandBarLayout::Integrated);
            let index = settings_ui::adaptive_choice(ui, &labels, selected)?;
            Some([CommandBarLayout::Traditional, CommandBarLayout::Integrated][index])
        })
}

#[test]
fn both_layouts_can_be_selected_in_wide_and_narrow_settings_windows() {
    use egui::accesskit::{Role, Toggled};
    use egui::{Event, PointerButton, RawInput};
    use CommandBarLayout::{Integrated, Traditional};

    for width in [240.0, 580.0] {
        let ctx = settings_ui::context_with_icon_font();
        ctx.enable_accesskit();
        let frame = |current, events| {
            let mut selection = None;
            let input = RawInput {
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                ui.set_width(width);
                selection = choice(ui, current);
            });
            (selection, output.platform_output.accesskit_update.unwrap())
        };
        for (current, expected) in [
            (Traditional, Integrated),
            (Integrated, Traditional),
            (Traditional, Traditional),
        ] {
            let (selection, tree) = frame(current, vec![]);
            assert_eq!(selection, None);
            let options: Vec<_> = tree
                .nodes
                .iter()
                .map(|(_, node)| node)
                .filter(|node| node.role() == Role::RadioButton)
                .collect();
            assert_eq!(options.len(), 2);
            let label = match expected {
                Traditional => t!("settings.command_bar_traditional"),
                Integrated => t!("settings.command_bar_integrated"),
            };
            let option = options
                .iter()
                .find(|node| node.label() == Some(label.as_ref()))
                .unwrap();
            let toggled = if current == expected {
                Toggled::True
            } else {
                Toggled::False
            };
            assert_eq!(option.toggled(), Some(toggled));
            let bounds = option.bounds().unwrap();
            assert!(bounds.x1 <= f64::from(width));
            let pos = egui::pos2(
                bounds.x0.midpoint(bounds.x1) as f32,
                bounds.y0.midpoint(bounds.y1) as f32,
            );
            for pressed in [true, false] {
                let event = Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                };
                let (picked, _) = frame(current, vec![Event::PointerMoved(pos), event]);
                assert_eq!(
                    picked,
                    (!pressed && current != expected).then_some(expected)
                );
            }
        }
    }
}
