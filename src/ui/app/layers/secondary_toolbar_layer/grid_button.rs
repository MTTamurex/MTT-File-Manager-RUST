use crate::domain::file_entry::ViewMode;
use crate::domain::grid_preferences::ThumbnailLayout;
use crate::ui::components::appearance_settings::grid_layout_choices;
use crate::ui::{svg_icons::SvgIconManager, theme, widgets};
use eframe::egui;
use rust_i18n::t;

#[cfg(test)]
mod tests;

pub(super) const ARROW_WIDTH: f32 = 18.0;

#[derive(Debug, PartialEq)]
pub(super) enum Action {
    Activate,
    Choose(ThumbnailLayout),
}

pub(super) fn show(
    ui: &mut egui::Ui,
    icons: &mut SvgIconManager,
    view: ViewMode,
    current: ThumbnailLayout,
    computer: bool,
) -> Option<Action> {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let label = t!("secondary_toolbar.grid");
        let grid = widgets::toggle_icon_button(
            ui,
            icons,
            theme::ICON_GRID,
            view == ViewMode::Grid,
            &label,
        );
        grid.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::Button,
                ui.is_enabled(),
                view == ViewMode::Grid,
                label.as_ref(),
            )
        });
        // Drive cards have their own geometry, but the main Grid shortcut still works.
        if computer {
            ui.disable();
        }
        let picked = layout_menu(ui, current);
        if grid.clicked() {
            Some(Action::Activate)
        } else {
            picked.map(Action::Choose)
        }
    })
    .inner
}

fn layout_menu(ui: &mut egui::Ui, current: ThumbnailLayout) -> Option<ThumbnailLayout> {
    let id = ui.make_persistent_id("grid_layout_menu");
    let (rect, arrow) = ui.allocate_exact_size(egui::vec2(ARROW_WIDTH, 28.0), egui::Sense::click());
    let label = t!("settings.grid_layout");
    arrow.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label.as_ref())
    });
    if arrow.hovered() || egui::Popup::is_id_open(ui.ctx(), id) {
        let fill = if ui.visuals().dark_mode {
            theme::color_dark_hover()
        } else {
            theme::color_hover()
        };
        ui.painter().rect_filled(rect, theme::PADDING_SM, fill);
    }
    let center = rect.center();
    ui.painter().line(
        vec![
            center + egui::vec2(-4.0, -2.0),
            center + egui::vec2(0.0, 2.0),
            center + egui::vec2(4.0, -2.0),
        ],
        egui::Stroke::new(1.5, ui.visuals().text_color()),
    );
    if !ui.is_enabled() {
        egui::Popup::close_id(ui.ctx(), id);
        return None;
    }
    let arrow = arrow
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label);
    let mut picked = None;
    egui::Popup::menu(&arrow)
        .id(id)
        .style(super::menu_popup_style)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| {
            ui.set_min_width(120.0);
            for (layout, label) in grid_layout_choices() {
                if ui.selectable_label(current == layout, label).clicked() {
                    picked = Some(layout);
                }
            }
        });
    picked
}
