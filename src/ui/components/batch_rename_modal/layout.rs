use super::validation::Summary;
use super::{settings_ui, SettingsIcon};
use crate::ui::theme;
use eframe::egui::{self, Color32, Rect, RichText, Stroke};
use rust_i18n::t;

/// Space between the dialog edge or a divider and its content.
pub(super) const PADDING: f32 = 20.0;
/// The same space in a dialog too short for full padding.
const COMPACT_PADDING: f32 = 8.0;

/// Whether the dialog is too short for full padding around its sections.
pub(super) fn is_compact(ui: &egui::Ui) -> bool {
    ui.available_height() < 26.0 * text_height(ui)
}

pub(super) fn padding(compact: bool) -> f32 {
    if compact {
        COMPACT_PADDING
    } else {
        PADDING
    }
}
const CORNER_RADIUS: u8 = 14;
pub(super) const CONTROL_RADIUS: u8 = 8;

pub(super) fn text_height(ui: &egui::Ui) -> f32 {
    ui.text_style_height(&egui::TextStyle::Body).max(14.0)
}

pub(super) fn backdrop(ctx: &egui::Context) -> bool {
    let screen = ctx.viewport_rect();
    egui::Area::new(egui::Id::new("batch_rename_backdrop"))
        .fixed_pos(screen.min)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            let (rect, response) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_black_alpha(72));
            response.clicked()
        })
        .inner
}

pub(super) fn window(ctx: &egui::Context, opening: bool) -> egui::Window<'static> {
    let colors = theme::settings_colors(ctx);
    // Sections pad themselves so the parameters panel can reach the edges.
    let frame = egui::Frame::new()
        .fill(theme::effects::overlay(ctx, colors.content))
        .stroke(Stroke::new(1.0, colors.card_border))
        .corner_radius(CORNER_RADIUS)
        .inner_margin(egui::Margin::ZERO);
    // Window limits are outer dimensions; egui accounts for the frame and its margins.
    let cap = (ctx.content_rect().size() * 0.94).max(egui::Vec2::splat(1.0));
    let default = egui::vec2(960.0, 660.0).min(cap);
    let minimum = if opening {
        default
    } else {
        egui::vec2(640.0, 420.0).min(cap)
    };
    let max = if opening { default } else { cap };
    egui::Window::new("")
        .id(egui::Id::new("batch_rename_modal"))
        .title_bar(false)
        .resizable(true)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .order(egui::Order::Foreground)
        .frame(frame)
        .default_size(default)
        .min_size(minimum)
        .max_size(max)
}

fn padded(compact: bool, vertical: f32) -> egui::Frame {
    let vertical = if compact { COMPACT_PADDING } else { vertical };
    egui::Frame::new().inner_margin(egui::Margin::symmetric(
        padding(compact) as i8,
        vertical as i8,
    ))
}

pub(super) fn header(ui: &mut egui::Ui, count: usize, compact: bool) -> bool {
    const ICON_SIZE: f32 = 22.0;
    const CLOSE_SIZE: f32 = 28.0;
    let colors = theme::settings_colors(ui.ctx());
    let title_font = egui::FontId::proportional(18.0);
    padded(compact, 16.0)
        .show(ui, |ui| {
            // Lay the parts out on explicit rects so the icon, the two-line
            // title block and the close button share one vertical centre.
            let title_height = ui.fonts_mut(|fonts| fonts.row_height(&title_font));
            let block_height = title_height + 2.0 + text_height(ui);
            let (row, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), block_height.max(CLOSE_SIZE)),
                egui::Sense::hover(),
            );
            let center_y = row.center().y;
            settings_ui::paint_icon(
                ui.painter(),
                SettingsIcon::Rename,
                egui::pos2(row.left() + ICON_SIZE / 2.0, center_y),
                ICON_SIZE,
                colors.accent,
            );
            let close = Rect::from_center_size(
                egui::pos2(row.right() - CLOSE_SIZE / 2.0, center_y),
                egui::Vec2::splat(CLOSE_SIZE),
            );
            let titles = Rect::from_min_max(
                egui::pos2(row.left() + ICON_SIZE + 12.0, center_y - block_height / 2.0),
                egui::pos2(close.left() - 8.0, center_y + block_height / 2.0),
            );
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(titles)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add(
                        egui::Label::new(
                            RichText::new(t!("batch_rename.heading"))
                                .font(title_font)
                                .strong()
                                .color(colors.text),
                        )
                        .truncate(),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(t!("batch_rename.selected", count = count))
                                .color(colors.secondary),
                        )
                        .truncate(),
                    );
                },
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(close), |ui| {
                settings_ui::icon_button(ui, SettingsIcon::Close, &t!("batch_rename.close"))
                    .clicked()
            })
            .inner
        })
        .inner
}

/// A full-width rule between the dialog's sections.
pub(super) fn divider(ui: &mut egui::Ui) {
    let color = theme::settings_colors(ui.ctx()).card_border;
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, Stroke::new(1.0, color));
}

/// Splits the body into the parameters panel, which fills its side of the
/// dialog, and the preview area.
pub(super) fn panels(ui: &mut egui::Ui, height: f32) -> (Rect, Rect) {
    let width = ui.available_width();
    let em = text_height(ui);
    let panel_width = (width * 0.33).clamp(15.0 * em, 22.0 * em).min(width * 0.42);
    let (body, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let left = Rect::from_min_size(body.min, egui::vec2(panel_width, height));
    let right = Rect::from_min_max(egui::pos2(left.right(), body.top()), body.max);
    ui.painter()
        .rect_filled(left, 0.0, theme::settings_colors(ui.ctx()).sidebar);
    (left, right)
}

fn button_height(ui: &egui::Ui) -> f32 {
    (text_height(ui) + 16.0).max(ui.spacing().interact_size.y)
}

const FOOTER_PADDING_Y: f32 = 14.0;

pub(super) fn footer_height(ui: &egui::Ui, narrow: bool, compact: bool) -> f32 {
    let vertical = if compact {
        COMPACT_PADDING
    } else {
        FOOTER_PADDING_Y
    };
    button_height(ui)
        + 2.0 * vertical
        + 1.0
        + if narrow {
            text_height(ui).max(18.0) + ui.spacing().item_spacing.y
        } else {
            0.0
        }
}

pub(super) fn footer(
    ui: &mut egui::Ui,
    summary: &Summary,
    waiting: bool,
    narrow: bool,
    compact: bool,
) -> (bool, bool, Option<usize>) {
    padded(compact, FOOTER_PADDING_Y)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut jump = if narrow {
                summary.render(ui, waiting)
            } else {
                None
            };
            let height = button_height(ui);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), height),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    let (rename, cancel) = buttons(ui, summary, waiting, height);
                    if !narrow {
                        jump = ui
                            .with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                summary.render(ui, waiting)
                            })
                            .inner;
                    }
                    (rename.clicked(), cancel.clicked(), jump)
                },
            )
            .inner
        })
        .inner
}

fn buttons(
    ui: &mut egui::Ui,
    summary: &Summary,
    waiting: bool,
    height: f32,
) -> (egui::Response, egui::Response) {
    let colors = theme::settings_colors(ui.ctx());
    ui.spacing_mut().button_padding.x = 16.0;
    ui.spacing_mut().item_spacing.x = 10.0;
    let count = summary.ready();
    let label = match (waiting, count) {
        (true, _) => t!("secondary_toolbar.rename"),
        (false, 1) => t!("batch_rename.btn_rename_one"),
        (false, _) => t!("batch_rename.btn_rename", count = count),
    };
    let rename = ui.add_enabled(
        !waiting && count > 0,
        egui::Button::new(
            RichText::new(label)
                .strong()
                .color(theme::accent_text_color(ui.ctx())),
        )
        .truncate()
        .corner_radius(CONTROL_RADIUS)
        .min_size(egui::vec2(0.0, height))
        .fill(colors.accent),
    );
    let cancel = ui.add(
        egui::Button::new(RichText::new(t!("batch_rename.btn_cancel")).color(colors.text))
            .corner_radius(CONTROL_RADIUS)
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0, colors.card_border))
            .min_size(egui::vec2(0.0, height)),
    );
    (rename, cancel)
}
