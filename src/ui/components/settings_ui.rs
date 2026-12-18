//! Shared UI kit for the settings window: page headers, sidebar navigation,
//! grouped setting cards and rows, badges, segmented/radio choice controls,
//! switch toggles and compact toolbar buttons.

use crate::ui::theme;
use eframe::egui::{
    self, Color32, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2, WidgetInfo, WidgetType,
};

const SEGMENT_HEIGHT: f32 = 30.0;
const SEGMENT_PADDING: f32 = 3.0;
pub(crate) const SEGMENTED_CHOICE_HEIGHT: f32 = SEGMENT_HEIGHT + 2.0 * SEGMENT_PADDING;
const OPTION_ROW_HEIGHT: f32 = 36.0;

mod badge;
mod choice_list;
mod group;
mod headers;
mod icon;
mod nav;
mod row;
mod status_message;
mod style;
mod tool_button;
pub use badge::Badge;
pub use choice_list::{choice_list, choice_list_with_details};
pub(crate) use group::use_card_control_colors;
pub use group::{Card, Group};
pub use headers::section_header;
#[cfg(test)]
pub(crate) use icon::context_with_icon_font;
pub use icon::{icon_button, icon_tile, icon_toggle_button, paint_icon, SettingsIcon};
pub use nav::nav_item;
pub use row::{hint, warning_hint, SettingRow};
pub use status_message::{status_message, StatusVisual, Tone};
pub(crate) use style::SPACE_MD;
pub use tool_button::{tool_separator, ToolButton};

pub(crate) fn accent_tint(ctx: &egui::Context) -> Color32 {
    if let Some(p) = theme::current_palette(ctx) {
        return p.selection;
    }
    if ctx.global_style().visuals.dark_mode {
        Color32::from_rgba_unmultiplied(0, 120, 215, 55)
    } else {
        Color32::from_rgba_unmultiplied(0, 120, 215, 24)
    }
}

pub(crate) fn hover_fill(ctx: &egui::Context) -> Color32 {
    if let Some(p) = theme::current_palette(ctx) {
        return p.hover;
    }
    if ctx.global_style().visuals.dark_mode {
        theme::color_dark_hover()
    } else {
        theme::color_hover()
    }
}

pub(crate) fn paint_focus_outline(ui: &egui::Ui, rect: Rect, radius: f32) {
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, theme::accent_color(ui.ctx())),
        StrokeKind::Inside,
    );
}

fn radio_arrow_target(
    ui: &mut egui::Ui,
    focused: usize,
    option_count: usize,
    previous_keys: &[egui::Key],
    next_keys: &[egui::Key],
) -> Option<usize> {
    if option_count == 0 {
        return None;
    }

    let (previous, next) = ui.input_mut(|input| {
        let mut previous = false;
        for &key in previous_keys {
            previous |= input.consume_key(egui::Modifiers::NONE, key);
        }
        let mut next = false;
        for &key in next_keys {
            next |= input.consume_key(egui::Modifiers::NONE, key);
        }
        (previous, next)
    });
    if previous || next {
        ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    }

    match (previous, next) {
        (true, false) => Some((focused + option_count - 1) % option_count),
        (false, true) => Some((focused + 1) % option_count),
        _ => None,
    }
}

/// Horizontal segmented control (Windows 11 style).
/// Returns the index of the clicked segment, if any.
pub fn segmented_choice(ui: &mut egui::Ui, labels: &[&str], selected: usize) -> Option<usize> {
    segmented_choice_with_tooltips(ui, labels, &[], selected)
}

/// [`segmented_choice`] whose segments show `tooltips[i]` while hovered.
pub fn segmented_choice_with_tooltips(
    ui: &mut egui::Ui,
    labels: &[&str],
    tooltips: &[&str],
    selected: usize,
) -> Option<usize> {
    let dark_mode = ui.visuals().dark_mode;
    let font_id = egui::FontId::proportional(13.0);
    let text_color = theme::text_color(ui.ctx());

    let mut max_text_width: f32 = 0.0;
    for label in labels {
        let galley = ui
            .painter()
            .layout_no_wrap(label.to_string(), font_id.clone(), text_color);
        max_text_width = max_text_width.max(galley.rect.width());
    }
    let seg_w = max_text_width + 24.0;
    let size = Vec2::new(
        seg_w * labels.len() as f32 + SEGMENT_PADDING * 2.0,
        SEGMENTED_CHOICE_HEIGHT,
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let mut activated = None;
    let mut focused = None;

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let container = if dark_mode {
            Color32::from_white_alpha(12)
        } else {
            Color32::from_black_alpha(15)
        };
        painter.rect_filled(rect, 7.0, container);
    }

    for (i, label) in labels.iter().enumerate() {
        let seg_rect = Rect::from_min_size(
            Pos2::new(
                rect.min.x + SEGMENT_PADDING + i as f32 * seg_w,
                rect.min.y + SEGMENT_PADDING,
            ),
            Vec2::new(seg_w, SEGMENT_HEIGHT),
        );
        let mut segment_response = ui
            .interact(seg_rect, response.id.with(i), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if let Some(tooltip) = tooltips.get(i) {
            segment_response = segment_response.on_hover_text(*tooltip);
        }
        let is_selected = i == selected;
        segment_response.widget_info(|| {
            WidgetInfo::selected(
                WidgetType::RadioButton,
                ui.is_enabled(),
                is_selected,
                *label,
            )
        });

        if ui.is_rect_visible(seg_rect) {
            let painter = ui.painter();
            if is_selected {
                let fill = accent_tint(ui.ctx());
                let stroke = Stroke::new(1.0, theme::accent_color(ui.ctx()));
                painter.rect(seg_rect, 5.0, fill, stroke, StrokeKind::Inside);
            } else if segment_response.hovered() || segment_response.has_focus() {
                painter.rect_filled(
                    seg_rect,
                    5.0,
                    if dark_mode {
                        Color32::from_white_alpha(8)
                    } else {
                        Color32::from_black_alpha(8)
                    },
                );
            }
            painter.text(
                seg_rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                font_id.clone(),
                text_color,
            );
            if segment_response.has_focus() {
                paint_focus_outline(ui, seg_rect, 5.0);
            }
        }

        if segment_response.clicked() && !is_selected {
            activated = Some(i);
        }
        if segment_response.has_focus() {
            focused = Some(i);
        }
    }

    if let Some(focused) = focused {
        if let Some(target) = radio_arrow_target(
            ui,
            focused,
            labels.len(),
            &[egui::Key::ArrowLeft],
            &[egui::Key::ArrowRight],
        ) {
            ui.memory_mut(|memory| memory.request_focus(response.id.with(target)));
            return (target != selected).then_some(target);
        }
    }
    activated
}

/// Label + switch row (Windows 11 style). Returns true when toggled.
pub fn toggle_row(ui: &mut egui::Ui, label: &str, value: &mut bool) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::click());
    let mut response = response.on_hover_cursor(egui::CursorIcon::PointingHand);

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.text(
            Pos2::new(rect.min.x, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(13.0),
            theme::text_color(ui.ctx()),
        );
        let track = Rect::from_min_size(
            Pos2::new(rect.max.x - 40.0, rect.center().y - 10.0),
            Vec2::new(40.0, 20.0),
        );
        paint_switch(
            ui,
            track,
            *value,
            response.hovered() || response.has_focus(),
        );
        if response.has_focus() {
            paint_focus_outline(ui, rect, 4.0);
        }
    }

    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *value, label));
    response.changed()
}

/// Standalone switch control (40x20).
pub fn toggle_switch(
    ui: &mut egui::Ui,
    value: &mut bool,
    accessible_label: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(40.0, 20.0), Sense::click());
    let mut response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if ui.is_rect_visible(rect) {
        paint_switch(ui, rect, *value, response.hovered() || response.has_focus());
        if response.has_focus() {
            paint_focus_outline(ui, rect, 10.0);
        }
    }
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        WidgetInfo::selected(
            WidgetType::Checkbox,
            ui.is_enabled(),
            *value,
            accessible_label,
        )
    });
    response
}

fn paint_switch(ui: &mut egui::Ui, track: Rect, on: bool, hovered: bool) {
    let dark_mode = ui.visuals().dark_mode;
    let painter = ui.painter();
    if !ui.is_enabled() {
        let visuals = &ui.visuals().widgets.noninteractive;
        painter.rect_filled(track, 10.0, visuals.bg_fill);
        painter.rect_stroke(track, 10.0, visuals.bg_stroke, StrokeKind::Inside);
        let x = if on {
            track.max.x - 10.0
        } else {
            track.min.x + 10.0
        };
        painter.circle_filled(Pos2::new(x, track.center().y), 6.0, visuals.fg_stroke.color);
        return;
    }
    if on {
        painter.rect_filled(track, 10.0, theme::accent_color(ui.ctx()));
        painter.circle_filled(
            Pos2::new(track.max.x - 10.0, track.center().y),
            6.0,
            Color32::WHITE,
        );
    } else {
        let border = if hovered {
            theme::accent_color(ui.ctx())
        } else if dark_mode {
            Color32::from_gray(130)
        } else {
            Color32::from_gray(140)
        };
        painter.rect_filled(track, 10.0, theme::input_bg_color(ui.ctx()));
        painter.rect_stroke(track, 10.0, Stroke::new(1.0, border), StrokeKind::Inside);
        let knob_color = if dark_mode {
            Color32::from_gray(190)
        } else {
            Color32::from_gray(90)
        };
        painter.circle_filled(
            Pos2::new(track.min.x + 10.0, track.center().y),
            5.0,
            knob_color,
        );
    }
}

/// Text input styled for use inside cards (visible fill + border on any background).
pub fn text_edit(ui: &mut egui::Ui, width: f32, text: &mut String) -> egui::Response {
    text_field(ui, width, egui::TextEdit::singleline(text))
}

pub fn text_field(ui: &mut egui::Ui, width: f32, field: egui::TextEdit<'_>) -> egui::Response {
    ui.scope(|ui| {
        let height = ui.spacing().interact_size.y.max(26.0);
        use_text_field_colors(ui);
        ui.add_sized([width, height], field)
    })
    .inner
}

pub(crate) fn use_text_field_colors(ui: &mut egui::Ui) {
    let colors = theme::settings_colors(ui.ctx());
    ui.visuals_mut().text_edit_bg_color = Some(theme::input_bg_color(ui.ctx()));
    ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, colors.card_border);
}

/// Title of a block inside a card (rule form, history, conflicts).
pub fn sub_header(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .size(style::GROUP_TITLE_SIZE)
            .strong()
            .color(theme::settings_colors(ui.ctx()).text),
    );
}

/// Compact rounded container for list rows (tags, organizer rules).
pub fn row_frame(ctx: &egui::Context) -> egui::Frame {
    let colors = theme::settings_colors(ctx);
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(style::CARD_PADDING_X, 8))
        .corner_radius(style::CARD_RADIUS)
        .fill(colors.card)
        .stroke(Stroke::new(1.0, colors.card_border))
}

/// Card for settings content that is not a list of setting rows (forms,
/// tables, information panels).
pub fn card_frame(ctx: &egui::Context) -> egui::Frame {
    let colors = theme::settings_colors(ctx);
    egui::Frame::new()
        .inner_margin(egui::Margin::same(style::CARD_PADDING_X))
        .corner_radius(style::CARD_RADIUS)
        .fill(colors.card)
        .stroke(Stroke::new(1.0, colors.card_border))
}

#[cfg(test)]
#[path = "settings_ui_tests.rs"]
mod tests;
