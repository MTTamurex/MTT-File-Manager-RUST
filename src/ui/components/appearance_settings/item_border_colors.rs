use crate::ui::components::settings_ui::{SettingRow, SettingsIcon};
use crate::ui::item_border_colors::{self, ItemBorderColors};
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(ui: &mut egui::Ui, app: &mut crate::app::ImageViewerApp) {
    let before = app.item_border_colors;
    SettingRow::new(&t!("settings.item_border_colors"))
        .icon(SettingsIcon::SelectNone)
        .stacked(ui, |ui| render_colors(ui, &mut app.item_border_colors));
    if app.item_border_colors != before {
        item_border_colors::remember(ui.ctx(), app.item_border_colors);
        app.item_border_colors_dirty = true;
        app.save_preferences();
    }
}

fn render_colors(ui: &mut egui::Ui, colors: &mut ItemBorderColors) {
    // Show the translucent default as it looks over the file panel in the RGB picker.
    let background = theme::palette::background(
        ui.ctx(),
        if ui.visuals().dark_mode {
            theme::COLOR_DARK_BG
        } else {
            egui::Color32::WHITE
        },
    );
    for (label, custom, default) in [
        (
            t!("settings.item_border_selected"),
            &mut colors.selection,
            theme::accent_color(ui.ctx()),
        ),
        (
            t!("settings.item_border_hover"),
            &mut colors.hover,
            background.blend(item_border_colors::default_hover(ui.ctx())),
        ),
    ] {
        let mut rgb = custom.unwrap_or([default.r(), default.g(), default.b()]);
        ui.horizontal(|ui| {
            if super::color_row::label_and_color_button(ui, &label, &mut rgb) {
                *custom = Some(rgb);
            }
            if custom.is_some()
                && ui
                    .button(t!("settings.file_type_restore_default").as_ref())
                    .clicked()
            {
                *custom = None;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoring_one_border_leaves_the_other_picker_unchanged() {
        let ctx = egui::Context::default();
        let mut colors = ItemBorderColors {
            selection: Some([10, 160, 70]),
            hover: Some([210, 80, 15]),
        };
        let frame = |colors: &mut ItemBorderColors, events| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| render_colors(ui, colors))
        };
        let restore = t!("settings.file_type_restore_default");
        for expected_hover in [Some([210, 80, 15]), None] {
            let output = frame(&mut colors, vec![]);
            let pos = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == restore.as_ref() => {
                        Some(text.pos + text.galley.size() / 2.0)
                    }
                    _ => None,
                })
                .expect("restore button");
            for pressed in [true, false] {
                let click = egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                };
                frame(&mut colors, vec![egui::Event::PointerMoved(pos), click]);
            }
            assert_eq!(colors.selection, None);
            assert_eq!(colors.hover, expected_hover);
        }
    }
}
