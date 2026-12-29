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
mod combo_button;
mod group;
mod headers;
mod icon;
pub(super) mod interaction;
mod nav;
pub(super) mod reveal;
mod row;
mod status_message;
mod style;
mod switches;
mod tool_button;
pub use badge::Badge;
pub use choice_list::{choice_list, choice_list_with_details};
pub(crate) use combo_button::combo_button;
pub(crate) use group::use_card_control_colors;
pub use group::{Card, Group};
pub use headers::section_header;
#[cfg(test)]
pub(crate) use icon::context_with_icon_font;
pub(crate) use icon::icon_toggle_button_sized;
pub use icon::{icon_button, icon_tile, icon_toggle_button, paint_icon, SettingsIcon};
pub use nav::nav_item;
pub use row::{hint, warning_hint, SettingRow};
pub use status_message::{status_message, StatusVisual, Tone};
pub(crate) use style::SPACE_MD;
pub use switches::{toggle_row, toggle_switch};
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
    show_segments(ui, labels, tooltips, selected, SegmentLayout::Equal)
}

/// Let a long translated option use more space without widening its neighbors.
pub(super) fn segmented_choice_by_content(
    ui: &mut egui::Ui,
    labels: &[&str],
    selected: usize,
) -> Option<usize> {
    show_segments(ui, labels, &[], selected, SegmentLayout::ByContent)
}

/// Stack the options if their translated labels do not fit on one line.
pub(super) fn adaptive_choice(
    ui: &mut egui::Ui,
    labels: &[&str],
    selected: usize,
) -> Option<usize> {
    show_segments(ui, labels, &[], selected, SegmentLayout::ByContentOrList)
}

enum SegmentLayout {
    Equal,
    ByContent,
    ByContentOrList,
}

fn show_segments(
    ui: &mut egui::Ui,
    labels: &[&str],
    tooltips: &[&str],
    selected: usize,
    layout: SegmentLayout,
) -> Option<usize> {
    let dark_mode = ui.visuals().dark_mode;
    let font_id = egui::FontId::proportional(13.0);
    let text_color = theme::text_color(ui.ctx());

    let mut widths = Vec::with_capacity(labels.len());
    for label in labels {
        let galley = ui
            .painter()
            .layout_no_wrap(label.to_string(), font_id.clone(), text_color);
        widths.push(galley.rect.width() + 24.0);
    }
    if matches!(layout, SegmentLayout::Equal) {
        let widest = widths.iter().copied().fold(0.0, f32::max);
        widths.fill(widest);
    }
    let size = Vec2::new(
        widths.iter().sum::<f32>() + SEGMENT_PADDING * 2.0,
        SEGMENTED_CHOICE_HEIGHT,
    );
    if matches!(layout, SegmentLayout::ByContentOrList) && size.x > ui.available_width() {
        return choice_list(ui, labels, selected);
    }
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

    let mut left = rect.left() + SEGMENT_PADDING;
    for (i, (label, width)) in labels.iter().zip(widths).enumerate() {
        let seg_rect = Rect::from_min_size(
            Pos2::new(left, rect.min.y + SEGMENT_PADDING),
            Vec2::new(width, SEGMENT_HEIGHT),
        );
        left += width;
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

        if interaction::clicked_inside(&segment_response) && !is_selected {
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
    let label = ui.label(
        RichText::new(text)
            .size(style::GROUP_TITLE_SIZE)
            .strong()
            .color(theme::settings_colors(ui.ctx()).text),
    );
    reveal::mark(ui, text, label.rect.expand(4.0));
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
