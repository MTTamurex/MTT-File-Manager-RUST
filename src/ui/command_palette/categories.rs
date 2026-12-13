use super::{keyboard::Keys, layout};
use crate::app::command_palette::{catalog::COMMANDS, CommandPaletteState};
use crate::ui::{
    components::settings_ui::{self, SettingsIcon},
    theme,
};
use eframe::egui;
use rust_i18n::t;

/// Returns whether the result filters changed and whether a control was activated.
pub(super) fn render(
    ui: &mut egui::Ui,
    bounds: egui::Rect,
    state: &mut CommandPaletteState,
    keys: &Keys,
    search: &egui::Response,
    opening: bool,
) -> (bool, bool) {
    let colors = theme::settings_colors(ui.ctx());
    let mut ui = layout::region(
        ui,
        bounds.shrink2(egui::vec2(layout::PADDING, 0.0)),
        "categories",
        egui::Layout::right_to_left(egui::Align::Center),
    );
    ui.spacing_mut().item_spacing.x = 6.0;
    let label = t!("command_palette.available_only");
    let width = ui
        .painter()
        .layout_no_wrap(
            label.to_string(),
            egui::TextStyle::Body.resolve(ui.style()),
            colors.text,
        )
        .size()
        .x;
    let available = if width + 28.0 <= ui.available_width() * 0.45 {
        let mut enabled = state.available_only;
        ui.checkbox(&mut enabled, label.as_ref())
    } else {
        let toggle = settings_ui::icon_toggle_button(
            &mut ui,
            SettingsIcon::CheckCircle,
            state.available_only,
            &label,
        );
        if toggle.has_focus() && state.available_only {
            settings_ui::paint_focus_outline(&ui, toggle.rect.shrink(3.0), 3.0);
        }
        toggle
    };
    let mut changed = keys.activates(&available);
    let mut activated = changed;
    if changed {
        state.available_only = !state.available_only;
        focus_search_on_click(&available, search);
    }
    let order = order();
    let stepped = step_category(state, &order, keys);
    changed |= stepped;
    let follow_focus = stepped && chip_focused(keys.focused);

    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.style_mut().always_scroll_the_only_direction = true;
        let mut scroll = egui::ScrollArea::horizontal()
            .id_salt("categories_scroll")
            .auto_shrink([false, true]);
        if opening {
            scroll = scroll.horizontal_scroll_offset(0.0);
        }
        scroll.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for &category in &order {
                    let label = t!(category.unwrap_or("command_palette.all"));
                    let selected = state.category == category;
                    let response = chip(ui, chip_id(category), &label, selected);
                    if follow_focus && selected {
                        // Keyboard focus follows the category chosen with the arrows.
                        response.request_focus();
                    }
                    if response.gained_focus() || (stepped && selected) {
                        response.scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
                    }
                    if keys.activates(&response) {
                        activated = true;
                        changed |= !selected;
                        state.category = category;
                        focus_search_on_click(&response, search);
                    }
                }
            });
        });
    });
    (changed, activated)
}

/// "All" followed by each category in catalog order.
fn order() -> Vec<Option<&'static str>> {
    let mut order = vec![None];
    for command in COMMANDS.iter() {
        let category = Some(command.category_key());
        if !order.contains(&category) {
            order.push(category);
        }
    }
    order
}

/// Stable, so keyboard handling can tell from the focused id alone that a chip has focus.
fn chip_id(category: Option<&'static str>) -> egui::Id {
    egui::Id::new(("command_palette_category", category))
}

/// Reads the live focus, not last frame's: egui moves Tab focus after the pass that drew it.
pub(super) fn chip_focused(focused: Option<egui::Id>) -> bool {
    focused.is_some_and(|id| order().into_iter().any(|category| chip_id(category) == id))
}

/// Applies ←/→ to the category filter without wrapping; returns whether it changed.
fn step_category(
    state: &mut CommandPaletteState,
    order: &[Option<&'static str>],
    keys: &Keys,
) -> bool {
    let Some(current) = order
        .iter()
        .position(|&category| category == state.category)
    else {
        return false;
    };
    let next = if keys.left {
        current.saturating_sub(1)
    } else if keys.right {
        (current + 1).min(order.len() - 1)
    } else {
        current
    };
    state.category = order[next];
    next != current
}

fn focus_search_on_click(response: &egui::Response, search: &egui::Response) {
    if response.clicked_by(egui::PointerButton::Primary) {
        search.request_focus();
    }
}

fn chip(ui: &mut egui::Ui, id: egui::Id, label: &str, selected: bool) -> egui::Response {
    let colors = theme::settings_colors(ui.ctx());
    let color = if selected {
        theme::selection_text_color(ui.ctx())
    } else {
        colors.secondary
    };
    let text = ui.painter().layout_no_wrap(
        label.to_owned(),
        egui::TextStyle::Body.resolve(ui.style()),
        color,
    );
    let size = egui::vec2(text.size().x + 16.0, (text.size().y + 6.0).max(24.0));
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let response = ui.interact(rect, id, egui::Sense::click());
    if selected {
        ui.painter()
            .rect_filled(rect, 5.0, settings_ui::accent_tint(ui.ctx()));
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, 5.0, settings_ui::hover_fill(ui.ctx()));
    }
    if response.has_focus() {
        settings_ui::paint_focus_outline(ui, rect, 5.0);
    }
    ui.painter()
        .galley(rect.center() - text.size() / 2.0, text, color);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, label)
    });
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}
