use crate::domain::folder_appearance::FolderAppearance;
use crate::ui::components::settings_ui::{self, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(ui: &mut egui::Ui, app: &mut crate::app::ImageViewerApp) {
    let choice = SettingRow::new(&t!("settings.folder_colors"))
        .icon(SettingsIcon::FolderFilled)
        .stacked(ui, |ui| choose(ui, app.folder_appearance));
    if choice != app.folder_appearance {
        app.folder_appearance = choice;
        app.apply_folder_appearance(ui.ctx());
        app.save_preferences();
        app.save_preferences_async();
    }
}

fn choose(ui: &mut egui::Ui, current: FolderAppearance) -> FolderAppearance {
    let labels = [
        t!("settings.folder_original"),
        t!("settings.folder_pastel_yellow"),
        t!("settings.folder_blue_gray"),
        t!("settings.folder_dark_slate_blue"),
        t!("settings.folder_lavender"),
        t!("settings.folder_custom"),
    ];
    let labels = labels.each_ref().map(|label| label.as_ref());
    let selected = FolderAppearance::ALL
        .iter()
        .position(|option| std::mem::discriminant(option) == std::mem::discriminant(&current))
        .unwrap_or_default();
    let choice = settings_ui::choice_list(ui, &labels, selected)
        .map(|index| FolderAppearance::ALL[index])
        .unwrap_or(current);
    let FolderAppearance::Custom(initial) = choice else {
        return choice;
    };

    // Start from the selected preset and keep the last edit when switching back.
    let id = egui::Id::new("folder_color_picker");
    let mut rgb = ui.data_mut(|data| {
        *data.get_temp_mut_or_insert_with(id, || current.color().unwrap_or(initial))
    });
    ui.horizontal(|ui| {
        let hex = FolderAppearance::Custom(rgb).preference();
        if super::color_row::label_and_color_button(ui, &hex, &mut rgb) {
            ui.data_mut(|data| data.insert_temp(id, rgb));
        }
    });
    // The swatch follows the drag; rebuild visible previews once on release.
    if ui.input(|input| input.pointer.primary_down()) {
        current
    } else {
        FolderAppearance::Custom(rgb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2, RawInput, Shape};

    fn pointer(pos: Pos2, pressed: bool) -> RawInput {
        RawInput {
            events: vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn custom_picker_starts_at_preset_and_applies_on_release() {
        let ctx = egui::Context::default();
        let mut current = FolderAppearance::BlueGray;
        let mut draw = |input| {
            let output = ctx.run_ui(input, |ui| {
                ui.set_width(420.0);
                current = choose(ui, current);
            });
            (current, output)
        };
        let (_, options) = draw(RawInput::default());
        let custom = options
            .shapes
            .iter()
            .rev()
            .find_map(|shape| match &shape.shape {
                Shape::Text(text) => Some(text.pos + text.galley.size() / 2.0),
                _ => None,
            })
            .expect("custom colour option");
        draw(pointer(custom, true));
        let (selected, output) = draw(pointer(custom, false));
        let [r, g, b] = FolderAppearance::BlueGray.color().unwrap();
        assert_eq!(selected, FolderAppearance::Custom([r, g, b]));
        let swatch = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Rect(rect) if rect.fill == egui::Color32::from_rgb(r, g, b) => {
                    Some(rect.rect.center())
                }
                _ => None,
            })
            .expect("colour button");
        draw(pointer(swatch, true));
        draw(pointer(swatch, false));
        let (_, popup) = draw(RawInput::default());
        let palette = popup
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                Shape::Mesh(mesh) => Some(mesh.calc_bounds()),
                _ => None,
            })
            .max_by_key(|rect| rect.area() as u32)
            .expect("colour palette");
        assert_eq!(draw(pointer(palette.center(), true)).0, selected);
        let end = palette.center() + egui::vec2(30.0, 20.0);
        let drag = RawInput {
            events: vec![Event::PointerMoved(end)],
            ..Default::default()
        };
        assert_eq!(draw(drag).0, selected);
        let changed = draw(pointer(end, false)).0;
        assert!(matches!(changed, FolderAppearance::Custom(_)));
        assert_ne!(changed, selected);
        assert_eq!(draw(RawInput::default()).0, changed);
    }
}
