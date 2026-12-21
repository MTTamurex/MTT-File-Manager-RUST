use eframe::egui;
use rust_i18n::t;

use crate::ui::components::settings_ui::{self, paint_icon, SettingsIcon, ToolButton};
use crate::ui::theme;

pub(crate) const THUMB_MAX_W: f32 = 120.0;
pub(crate) const THUMB_MAX_H: f32 = 170.0;
pub(crate) const SLOT_GAP: f32 = 8.0;
const SLOT_PADDING: f32 = 6.0;
const NUMBER_AREA: f32 = 26.0;

pub(crate) fn slot_height(thumbnail_height: f32) -> f32 {
    SLOT_PADDING + thumbnail_height + NUMBER_AREA
}

pub(crate) fn sidebar(
    root_ui: &mut egui::Ui,
    id: &'static str,
    contents: impl FnOnce(&mut egui::Ui, bool),
) -> egui::Response {
    let colors = theme::settings_colors(root_ui.ctx());
    egui::Panel::left(id)
        .resizable(true)
        .default_size(180.0)
        .size_range(150.0..=240.0)
        .frame(
            egui::Frame::new()
                .fill(theme::effects::bar(root_ui.ctx(), colors.sidebar))
                .inner_margin(egui::Margin::symmetric(8, 4)),
        )
        .show(root_ui, |ui| {
            let hide = sidebar_header(ui);
            let header = ui.min_rect();
            ui.painter().hline(
                header.x_range(),
                header.bottom() + 4.0,
                egui::Stroke::new(1.0, colors.card_border),
            );
            ui.add_space(8.0);
            contents(ui, hide);
            let inner = ui.max_rect();
            ui.painter().vline(
                inner.max.x + 8.0,
                inner.y_range().expand(4.0),
                egui::Stroke::new(1.0, colors.card_border),
            );
        })
        .response
}

fn sidebar_header(ui: &mut egui::Ui) -> bool {
    let colors = theme::settings_colors(ui.ctx());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (icon_rect, _) = ui.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::hover());
        paint_icon(
            ui.painter(),
            SettingsIcon::Layers,
            icon_rect.center(),
            16.0,
            colors.secondary,
        );
        ui.add(
            egui::Label::new(
                egui::RichText::new(t!("pdfviewer.thumbnails_title"))
                    .strong()
                    .color(colors.text),
            )
            .selectable(false)
            .truncate(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ToolButton::new(SettingsIcon::Sidebar, &t!("pdfviewer.sidebar_hide"))
                .show(ui)
                .clicked()
        })
        .inner
    })
    .inner
}

pub(crate) enum Thumbnail {
    Loading,
    Unavailable,
    Image(egui::TextureId),
}

pub(crate) fn paint_thumbnail(
    ui: &egui::Ui,
    response: &egui::Response,
    page: usize,
    current: bool,
    size: egui::Vec2,
    state: Thumbnail,
    paint_image: impl FnOnce(&egui::Painter, egui::Rect, egui::TextureId),
) {
    let slot = response.rect;
    if !ui.is_rect_visible(slot) {
        return;
    }
    let painter = ui.painter();
    let colors = theme::settings_colors(ui.ctx());
    if current {
        painter.rect(
            slot,
            6.0,
            settings_ui::accent_tint(ui.ctx()),
            egui::Stroke::new(1.0, colors.accent),
            egui::StrokeKind::Inside,
        );
    } else if response.hovered() {
        painter.rect_filled(slot, 6.0, colors.control);
    }

    let thumb = egui::Rect::from_min_size(
        egui::pos2(slot.center().x - size.x / 2.0, slot.top() + SLOT_PADDING),
        size,
    );
    if let Thumbnail::Image(texture) = state {
        painter.rect_filled(thumb, 0.0, egui::Color32::WHITE);
        paint_image(painter, thumb, texture);
    } else {
        painter.rect_filled(thumb, 0.0, colors.control);
        let status = match state {
            Thumbnail::Unavailable => t!("pdfviewer.thumbnail_unavailable"),
            _ => t!("pdfviewer.thumbnail_loading"),
        };
        painter.text(
            thumb.center(),
            egui::Align2::CENTER_CENTER,
            status,
            egui::FontId::proportional(11.0),
            colors.secondary,
        );
    }
    painter.rect_stroke(
        thumb,
        0.0,
        egui::Stroke::new(1.0, colors.card_border),
        egui::StrokeKind::Outside,
    );
    painter.text(
        egui::pos2(slot.center().x, thumb.bottom() + NUMBER_AREA / 2.0),
        egui::Align2::CENTER_CENTER,
        (page + 1).to_string(),
        egui::TextStyle::Body.resolve(ui.style()),
        if current {
            colors.accent
        } else {
            colors.secondary
        },
    );
}
