use super::*;
use egui::{pos2, vec2, Align2, Rect, Response, Sense, Stroke, StrokeKind, TextStyle};

const ICON: f32 = 16.0;
const PAD: f32 = 11.0;
const GAP: f32 = 6.0;
const RADIUS: f32 = 7.0;

fn text_width(ui: &egui::Ui, label: &str) -> f32 {
    ui.painter()
        .layout_no_wrap(
            label.to_owned(),
            TextStyle::Button.resolve(ui.style()),
            theme::text_color(ui.ctx()),
        )
        .size()
        .x
}

/// The plus is a small mark inside the bookmark supplied by the selected pack.
pub(super) fn bookmark(ui: &egui::Ui, center: egui::Pos2, color: egui::Color32, add: bool) {
    settings_ui::paint_icon(ui.painter(), SettingsIcon::Bookmark, center, ICON, color);
    if add {
        let center = center - vec2(0.0, 1.5);
        let stroke = Stroke::new(1.2, color);
        ui.painter()
            .hline(center.x - 2.0..=center.x + 2.0, center.y, stroke);
        ui.painter()
            .vline(center.x, center.y - 2.0..=center.y + 2.0, stroke);
    }
}

fn trigger(
    ui: &egui::Ui,
    rect: Rect,
    kind: SavedPopup,
    open: bool,
    enabled: bool,
    label: &str,
) -> (Response, egui::Color32) {
    let colors = theme::settings_colors(ui.ctx());
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let mut response = ui.interact(rect, anchor_id(kind), sense);
    let (fill, border, text) = if open || (enabled && response.is_pointer_button_down_on()) {
        (
            settings_ui::accent_tint(ui.ctx()),
            colors.accent,
            colors.accent,
        )
    } else if !enabled {
        (colors.content, colors.card_border, colors.secondary)
    } else if response.hovered() || response.has_focus() {
        (colors.control_hover, colors.card_border, colors.text)
    } else {
        (colors.control, colors.card_border, colors.text)
    };
    ui.painter().rect(
        rect,
        RADIUS,
        fill,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    if enabled {
        response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.has_focus() {
            settings_ui::paint_focus_outline(ui, rect, RADIUS);
        }
    }
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, open, label));
    (response, text)
}

pub(super) fn count(ui: &egui::Ui, value: usize, right: egui::Pos2) {
    let colors = theme::settings_colors(ui.ctx());
    let text = ui.painter().layout_no_wrap(
        value.to_string(),
        egui::FontId::proportional(11.0),
        colors.secondary,
    );
    let size = vec2(
        (text.size().x + 10.0).max(18.0),
        (text.size().y + 4.0).max(18.0),
    );
    let rect = Align2::RIGHT_CENTER.anchor_size(right, size);
    ui.painter().rect_filled(rect, 5.0, colors.content);
    ui.painter()
        .galley(rect.center() - text.size() / 2.0, text, colors.secondary);
}

pub(super) fn header(ui: &mut egui::Ui, search: &GlobalSearchState) -> Response {
    let label = t!("search.saved");
    let value = search.saved.entries.len();
    let open = search.saved.popup == Some(SavedPopup::Menu);
    let count_width = (text_width(ui, &value.to_string()) + 10.0).max(18.0);
    let compact = 2.0 * PAD + ICON + GAP + count_width + GAP + 10.0;
    let full = compact + text_width(ui, &label) + GAP;
    // Preserve space for the file-operation indicator and the close button.
    let show_label = full + 106.0 <= ui.available_width();
    let width = if show_label { full } else { compact };
    let (_, rect) = ui.allocate_space(vec2(width, layout::CONTROL_HEIGHT));
    let tooltip = format!("{label} ({value})");
    let (response, color) = trigger(
        ui,
        rect,
        SavedPopup::Menu,
        open,
        search.rename_state.is_none(),
        &tooltip,
    );
    let y = rect.center().y;
    bookmark(ui, pos2(rect.left() + PAD + ICON / 2.0, y), color, false);
    if show_label {
        ui.painter().text(
            pos2(rect.left() + PAD + ICON + GAP, y),
            Align2::LEFT_CENTER,
            &label,
            TextStyle::Button.resolve(ui.style()),
            color,
        );
    }
    count(ui, value, pos2(rect.right() - PAD - 10.0 - GAP, y));
    let arrow = pos2(rect.right() - PAD - 5.0, y);
    let dy = if open { -2.0 } else { 2.0 };
    ui.painter().add(egui::Shape::line(
        vec![
            arrow + vec2(-4.0, -dy),
            arrow + vec2(0.0, dy),
            arrow + vec2(4.0, -dy),
        ],
        Stroke::new(1.4, color),
    ));
    if !show_label && !open {
        response.on_hover_text(tooltip)
    } else {
        response
    }
}

pub(crate) fn save_width(ui: &egui::Ui, available: f32) -> f32 {
    let width = 2.0 * PAD + ICON + GAP + text_width(ui, &t!("search.save_current"));
    if available - width < 190.0 {
        layout::SEARCH_HEIGHT
    } else {
        width
    }
}

pub(super) fn can_save(search: &GlobalSearchState, tags: &Tags) -> bool {
    search.rename_state.is_none()
        && !search.saved.busy()
        && SavedSearch::can_save(search)
        && search.tag_filter.tags_available(|id| tags.contains_key(id))
}

pub(super) fn save(ui: &egui::Ui, search: &GlobalSearchState, tags: &Tags, rect: Rect) -> Response {
    let label = t!("search.save_current");
    let open = search.saved.popup == Some(SavedPopup::Save);
    // The form already validates its own Save action while the overlay is locked.
    let enabled = open || can_save(search, tags);
    let (response, color) = trigger(ui, rect, SavedPopup::Save, open, enabled, &label);
    let center = rect.center();
    if rect.width() <= rect.height() + 1.0 {
        bookmark(ui, center, color, true);
    } else {
        bookmark(
            ui,
            pos2(rect.left() + PAD + ICON / 2.0, center.y),
            color,
            true,
        );
        ui.painter().text(
            pos2(rect.left() + PAD + ICON + GAP, center.y),
            Align2::LEFT_CENTER,
            &label,
            TextStyle::Button.resolve(ui.style()),
            color,
        );
    }
    if open {
        return response;
    }
    let tip = if search.query.trim().is_empty() && !enabled {
        t!("search.saved_hint")
    } else if search.regex_error == Some(RegexSearchError::InvalidPattern) {
        t!("search.regex_invalid")
    } else if !enabled && !search.loading && !search.saved.busy() {
        t!("search.saved_unavailable")
    } else {
        t!("search.save_tip")
    };
    response.on_hover_text(tip)
}
