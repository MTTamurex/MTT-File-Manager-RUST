//! Lay out each cell once, then advance by the tallest cell. A long value
//! can never push just one side of the comparison out of alignment.
use super::*;
use egui::{pos2, Rect, UiBuilder};

/// Reserve the actual wrapped height of the warnings. In very short windows
/// let them scroll with the rows so the comparison remains usable.
pub(super) fn body<R>(
    ui: &mut egui::Ui,
    has_hardlinks: bool,
    reset_scroll: bool,
    matrix: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let colors = style::colors(ui.ctx());
    let margin = Margin::symmetric(14, 10);
    let width = ui.available_width() - margin.sum().x - style::ICON_SIZE - 7.0;
    let note = |icon, color, text: &str| {
        let galley = ui.painter().layout(
            text.to_owned(),
            egui::FontId::proportional(style::BODY_SIZE),
            color,
            width.max(1.0),
        );
        (icon, color, galley)
    };
    let notes = [
        Some(note(
            SettingsIcon::Warning,
            colors.warning,
            &t!("disk_analysis.dup_review_freshness"),
        )),
        has_hardlinks.then(|| {
            note(
                SettingsIcon::Warning,
                colors.warning,
                &t!("disk_analysis.dup_review_hardlinks"),
            )
        }),
        Some(note(
            SettingsIcon::Info,
            colors.secondary,
            &t!("disk_analysis.dup_review_allocation_note"),
        )),
    ];
    let gap = 5.0;
    let height = 1.0 + margin.sum().y - gap
        + notes
            .iter()
            .flatten()
            .map(|(_, _, text)| text.size().y.max(style::ICON_SIZE) + gap)
            .sum::<f32>();
    let footer = |ui: &mut egui::Ui| {
        divider(ui);
        Frame::new().inner_margin(margin).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = gap;
            for (icon, color, text) in notes.iter().flatten() {
                notice(ui, *icon, *color, text.clone());
            }
        });
    };
    let available = ui.available_height();
    let pinned = available - height >= 4.0 * style::COMPACT_HEIGHT;
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("duplicate_comparison_matrix")
        .auto_shrink([false, true])
        .min_scrolled_height(0.0)
        .max_height(if pinned {
            available - height
        } else {
            available
        });
    if reset_scroll {
        scroll = scroll.vertical_scroll_offset(0.0);
    }
    let result = scroll
        .show(ui, |ui| {
            let margin = if ui.available_width() < 520.0 { 8 } else { 14 };
            let result = Frame::new().inner_margin(margin).show(ui, matrix).inner;
            if !pinned {
                footer(ui);
            }
            result
        })
        .inner;
    if pinned {
        footer(ui);
    }
    result
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    Selectors,
    Property,
    Different,
    Actions,
}

pub(super) fn row(
    ui: &mut egui::Ui,
    label: &str,
    kind: Row,
    mut cell: impl FnMut(&mut egui::Ui, usize),
) {
    let colors = style::colors(ui.ctx());
    let area = ui.available_rect_before_wrap();
    let narrow = area.width() < 500.0;
    let pad = if narrow { 7.0 } else { 12.0 };
    let prop_w = if narrow {
        0.0
    } else {
        (area.width() * 0.17).clamp(134.0, 156.0)
    };
    let value_w = (area.width() - prop_w) * 0.5;
    let row_id = ui.next_auto_id();
    let bg = ui.painter().add(egui::Shape::Noop);
    let inset = if area.width() < 800.0 { 6.0 } else { 9.0 };
    let top = area.top() + inset;
    let mut make_cell = |col, x, y, w| {
        let rect = Rect::from_min_max(pos2(x + pad, y), pos2(x + w - pad, area.bottom().max(y)));
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt((row_id, col))
                .max_rect(rect)
                .layout(Layout::top_down(Align::Min)),
        );
        child.spacing_mut().item_spacing = vec2(7.0, 4.0);
        child.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        child
    };
    let mut property = make_cell(
        0,
        area.left(),
        top,
        if narrow { area.width() } else { prop_w },
    );
    if !narrow && matches!(kind, Row::Selectors | Row::Actions) {
        property.add_space(6.0);
    }
    property.label(
        RichText::new(label)
            .size(style::BODY_SIZE)
            .strong()
            .color(colors.secondary),
    );
    if kind == Row::Different {
        property.label(
            RichText::new(t!("disk_analysis.dup_review_different"))
                .size(style::CAPTION_SIZE)
                .color(colors.secondary),
        );
    }
    let mut bottom = property.min_rect().bottom();
    let value_top = if narrow { bottom + 5.0 } else { top };
    let values_left = area.left() + prop_w;
    for slot in 0..2 {
        let x = values_left + slot as f32 * value_w;
        let mut column = make_cell(slot + 1, x, value_top, value_w);
        cell(&mut column, slot);
        bottom = bottom.max(column.min_rect().bottom());
    }
    let row = Rect::from_min_max(area.min, pos2(area.right(), bottom + inset));
    let painter = ui.painter();
    let fill = match kind {
        Row::Property => colors.card,
        Row::Selectors | Row::Actions => colors.sidebar,
        Row::Different => crate::ui::disk_analysis::mix(colors.card, colors.secondary, 0.10),
    };
    let mut corners = egui::CornerRadius::ZERO;
    if kind == Row::Selectors {
        corners.nw = 6;
        corners.ne = 6;
    } else if kind == Row::Actions {
        corners.sw = 6;
        corners.se = 6;
    }
    painter.set(bg, egui::Shape::rect_filled(row, corners, fill));
    let line = Stroke::new(1.0, colors.card_border);
    if kind != Row::Selectors {
        painter.hline(row.x_range(), row.top(), line);
    }
    if !narrow {
        painter.vline(values_left, row.y_range(), line);
    }
    let split_top = if narrow { value_top - 2.0 } else { row.top() };
    painter.vline(values_left + value_w, split_top..=row.bottom(), line);
    ui.advance_cursor_after_rect(row);
}

pub(super) fn property(
    ui: &mut egui::Ui,
    label: &str,
    different: bool,
    cell: impl FnMut(&mut egui::Ui, usize),
) {
    row(
        ui,
        label,
        if different {
            Row::Different
        } else {
            Row::Property
        },
        cell,
    );
}
