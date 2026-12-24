//! Shared card frame and widgets of the cleanup modal phases.

use eframe::egui::{self, Color32, Margin, RichText, Vec2};

use crate::ui::theme;

const MODAL_WIDTH: f32 = 560.0;

/// Keep egui's native checkbox interaction and tri-state mark, including
/// keyboard focus, but distinguish it from the surrounding pane in every theme.
pub(super) fn checkbox_style(ui: &mut egui::Ui, selected: bool) {
    let colors = theme::settings_colors(ui.ctx());
    let on_accent = theme::accent_text_color(ui.ctx());
    let widgets = &mut ui.visuals_mut().widgets;
    for style in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
    ] {
        style.corner_radius = egui::CornerRadius::same(3);
        style.bg_stroke = egui::Stroke::new(1.0, colors.accent);
        if selected {
            style.bg_fill = colors.accent;
            style.fg_stroke = egui::Stroke::new(1.6, on_accent);
        }
    }
    widgets.inactive.bg_stroke.color = if selected {
        colors.accent
    } else {
        colors.secondary
    };
    if selected {
        widgets.hovered.bg_stroke.color = colors.text;
        widgets.active.bg_stroke.color = colors.text;
    }
}

pub(crate) fn modal_frame<R>(
    ctx: &egui::Context,
    screen_rect: egui::Rect,
    estimated_height: f32,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let modal_width = MODAL_WIDTH.min(screen_rect.width() - 32.0);
    let modal_x = (screen_rect.width() - modal_width) / 2.0;
    let modal_y = ((screen_rect.height() - estimated_height) / 2.0).max(24.0);

    egui::Area::new(egui::Id::from("cleanup_modal_card"))
        .fixed_pos(egui::pos2(modal_x, modal_y))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let dark_mode = ui.visuals().dark_mode;
            let bg_color = theme::palette::surface(
                ui.ctx(),
                if dark_mode {
                    Color32::from_rgb(50, 50, 50)
                } else {
                    Color32::from_rgb(250, 250, 250)
                },
            );
            let border_color = theme::palette::border(
                ui.ctx(),
                if dark_mode {
                    Color32::from_gray(70)
                } else {
                    Color32::from_gray(220)
                },
            );
            egui::Frame::new()
                .inner_margin(Margin {
                    left: 24,
                    right: 24,
                    top: 20,
                    bottom: 16,
                })
                .corner_radius(10.0)
                .fill(theme::effects::overlay(ctx, bg_color))
                .stroke(egui::Stroke::new(1.0, border_color))
                .shadow(egui::epaint::Shadow {
                    spread: 4,
                    blur: 12,
                    color: Color32::from_black_alpha(25),
                    offset: [0, 3],
                })
                .show(ui, |ui| {
                    ui.set_width(modal_width - 48.0);
                    content(ui)
                })
                .inner
        })
        .inner
}

pub(crate) fn title_label(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(
        RichText::new(text)
            .size(18.0)
            .strong()
            .color(theme::text_color(ui.ctx())),
    );
    ui.add_space(12.0);
}

pub(crate) fn secondary_button(ui: &mut egui::Ui, text: &str) -> bool {
    let button = ui.add_sized(
        Vec2::new(110.0, 34.0),
        egui::Button::new(
            RichText::new(text)
                .size(14.0)
                .color(theme::secondary_text_color(ui.ctx())),
        )
        .fill(Color32::TRANSPARENT)
        .stroke(egui::Stroke::new(
            1.0,
            theme::secondary_text_color(ui.ctx()),
        )),
    );
    super::settings_ui::interaction::clicked_inside(&button)
}

/// Height of the modal's footer button row.
pub(super) const BUTTON_ROW_HEIGHT: f32 = 34.0;

/// Right-aligned footer row with a fixed height. A plain `with_layout`
/// would claim all the height the `Area` had last frame, so the card could
/// never shrink again (e.g. after collapsing a category).
pub(crate) fn button_row(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), BUTTON_ROW_HEIGHT),
        egui::Layout::right_to_left(egui::Align::Center),
        add_contents,
    );
}

/// Fixed-size toggle chip (e.g. the age filter). Unlike `selectable_label`,
/// its size never depends on hover state: egui 0.35 counts a button's hover
/// stroke in its size, which made the whole card shift on mouse-over.
pub(crate) fn chip(ui: &mut egui::Ui, text: &str, selected: bool) -> egui::Response {
    const PADDING: Vec2 = Vec2::new(8.0, 3.0);
    let galley = egui::WidgetText::from(RichText::new(text).size(12.0)).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    let (rect, response) =
        ui.allocate_exact_size(galley.size() + PADDING * 2.0, egui::Sense::click());
    let visuals = ui.visuals();
    let fill = if selected {
        visuals.selection.bg_fill
    } else if response.hovered() {
        visuals.widgets.hovered.weak_bg_fill
    } else {
        Color32::TRANSPARENT
    };
    let text_color = if selected {
        visuals.selection.stroke.color
    } else {
        visuals.text_color()
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, fill);
    painter.galley(rect.min + PADDING, galley, text_color);
    response
}

/// Right padding inside scroll lists, wide enough for the floating
/// scrollbar at its hovered width (8 px bar + 2 px margins on each side).
pub(crate) const SCROLLBAR_GUTTER: f32 = 12.0;

/// Full-width vertical scroll area whose content never runs under the
/// app-wide floating scrollbar (which takes no layout space). Animations are
/// off inside so a bar computed from stale, taller content is not faded out
/// after the content shrinks.
pub(crate) fn scroll_area_with_bar_space(
    ui: &mut egui::Ui,
    max_height: f32,
    id_salt: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    ui.scope(|ui| {
        ui.style_mut().animation_time = 0.0;
        egui::ScrollArea::vertical()
            .max_height(max_height)
            .auto_shrink([false, true])
            .id_salt(id_salt)
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(Margin {
                        right: SCROLLBAR_GUTTER as i8,
                        ..Default::default()
                    })
                    .show(ui, add_contents);
            });
    });
}
