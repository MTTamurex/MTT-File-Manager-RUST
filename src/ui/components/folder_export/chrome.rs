//! Window frame of the export dialog: header, source bar, panel layout,
//! dividers and footer buttons.
use crate::ui::components::settings_ui::{self, SettingsIcon};
use crate::ui::theme;
use eframe::egui::{self, Color32, Rect, RichText, Stroke};
use rust_i18n::t;
use std::path::Path;

/// Space between the dialog edge or a divider and its content.
pub(super) const PADDING: f32 = 16.0;
const CORNER_RADIUS: u8 = 12;
pub(super) const CONTROL_RADIUS: u8 = 7;
pub(super) const PANEL_TITLE_SIZE: f32 = 15.0;
pub(super) const SECONDARY_SIZE: f32 = 12.5;

pub(super) fn text_height(ui: &egui::Ui) -> f32 {
    ui.text_style_height(&egui::TextStyle::Body).max(14.0)
}

/// Dims the app and blocks it while the dialog is open. Its layer is the
/// modal layer, so keyboard focus cannot reach the window behind it.
pub(super) fn backdrop(ctx: &egui::Context) {
    let screen = ctx.viewport_rect();
    let area = egui::Area::new(egui::Id::new("folder_export_backdrop"))
        .fixed_pos(screen.min)
        .order(egui::Order::Middle);
    ctx.memory_mut(|memory| memory.set_modal_layer(area.layer()));
    area.show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_black_alpha(72));
    });
}

pub(super) fn window(ctx: &egui::Context) -> egui::Window<'static> {
    let colors = theme::settings_colors(ctx);
    let frame = egui::Frame::new()
        .fill(theme::effects::overlay(ctx, colors.content))
        .stroke(Stroke::new(1.0, colors.card_border))
        .corner_radius(CORNER_RADIUS)
        .inner_margin(egui::Margin::ZERO);
    let cap = (ctx.content_rect().size() * 0.94).max(egui::Vec2::splat(1.0));
    egui::Window::new("")
        .id(egui::Id::new("folder_listing_export"))
        .title_bar(false)
        .resizable(true)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .order(egui::Order::Foreground)
        .frame(frame)
        .default_size(egui::vec2(1000.0, 680.0).min(cap))
        .min_size(egui::vec2(560.0, 420.0).min(cap))
        .max_size(cap)
}

fn padded(vertical: f32) -> egui::Frame {
    egui::Frame::new().inner_margin(egui::Margin::symmetric(PADDING as i8, vertical as i8))
}

/// Returns whether the close button was clicked. While `busy` it cancels.
pub(super) fn header(ui: &mut egui::Ui, busy: bool) -> bool {
    const ICON_SIZE: f32 = 22.0;
    const CLOSE_SIZE: f32 = 28.0;
    let colors = theme::settings_colors(ui.ctx());
    let title_font = egui::FontId::proportional(18.0);
    padded(12.0)
        .show(ui, |ui| {
            let title_height = ui.fonts_mut(|fonts| fonts.row_height(&title_font));
            let block_height = title_height + 2.0 + text_height(ui);
            let (row, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), block_height.max(CLOSE_SIZE)),
                egui::Sense::hover(),
            );
            let center_y = row.center().y;
            settings_ui::paint_icon(
                ui.painter(),
                SettingsIcon::Export,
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
                            RichText::new(t!("export_listing.heading"))
                                .font(title_font)
                                .strong()
                                .color(colors.text),
                        )
                        .truncate(),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(t!("export_listing.subtitle")).color(colors.secondary),
                        )
                        .truncate(),
                    );
                },
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(close), |ui| {
                let label = if busy {
                    t!("export_listing.cancel")
                } else {
                    t!("export_listing.close")
                };
                settings_ui::icon_button(ui, SettingsIcon::Close, &label).clicked()
            })
            .inner
        })
        .inner
}

/// The folder or drive being listed. Long paths are elided; hovering shows them in full.
pub(super) fn source_bar(ui: &mut egui::Ui, root: &Path) {
    let colors = theme::settings_colors(ui.ctx());
    let drive = root.parent().is_none();
    padded(8.0).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(18.0), egui::Sense::hover());
            let icon = if drive {
                SettingsIcon::Drive
            } else {
                SettingsIcon::Folder
            };
            settings_ui::paint_icon(ui.painter(), icon, rect.center(), 16.0, colors.secondary);
            ui.label(RichText::new(t!("export_listing.source")).color(colors.secondary));
            ui.add(
                egui::Label::new(RichText::new(root.to_string_lossy()).color(colors.text))
                    .truncate(),
            );
        });
    });
}

/// A full-width rule between the dialog's sections.
pub(super) fn divider(ui: &mut egui::Ui) {
    let color = theme::settings_colors(ui.ctx()).card_border;
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, Stroke::new(1.0, color));
}

pub(super) struct Panels {
    pub settings: Rect,
    pub available: Rect,
    pub order: Rect,
}

/// Splits the body into three side-by-side panels, or, when the dialog is
/// too narrow for three readable columns, stacks the two column panels.
pub(super) fn panels(ui: &mut egui::Ui, height: f32) -> Panels {
    let width = ui.available_width();
    let em = text_height(ui);
    let (body, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let colors = theme::settings_colors(ui.ctx());
    let three = width >= 46.0 * em;
    let settings_width = if three {
        (width * 0.31).clamp(16.0 * em, 22.0 * em)
    } else {
        (width * 0.42).clamp(14.0 * em, 18.0 * em)
    };
    let settings = Rect::from_min_size(body.min, egui::vec2(settings_width, height));
    let rest = Rect::from_min_max(egui::pos2(settings.right(), body.top()), body.max);
    let (available, order) = if three {
        let split = rest.left() + rest.width() * 0.52;
        (
            rest.with_max_x(split),
            Rect::from_min_max(egui::pos2(split, rest.top()), rest.max),
        )
    } else {
        let split = rest.top() + rest.height() * 0.55;
        (
            rest.with_max_y(split),
            Rect::from_min_max(egui::pos2(rest.left(), split), rest.max),
        )
    };
    let painter = ui.painter();
    painter.rect_filled(settings, 0.0, colors.sidebar);
    if three {
        painter.rect_filled(order, 0.0, colors.sidebar);
        painter.vline(
            order.left(),
            order.y_range(),
            Stroke::new(1.0, colors.card_border),
        );
    } else {
        painter.hline(
            order.x_range(),
            order.top(),
            Stroke::new(1.0, colors.card_border),
        );
    }
    painter.vline(
        settings.right(),
        settings.y_range(),
        Stroke::new(1.0, colors.card_border),
    );
    Panels {
        settings,
        available,
        order,
    }
}

pub(super) fn button_height(ui: &egui::Ui) -> f32 {
    (text_height(ui) + 14.0).max(ui.spacing().interact_size.y)
}

/// The size that fits every label, so the footer buttons match.
pub(super) fn button_size(ui: &egui::Ui, labels: &[&str]) -> egui::Vec2 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let padding = ui.spacing().button_padding.x * 2.0;
    let width = labels
        .iter()
        .map(|label| {
            ui.fonts_mut(|fonts| {
                fonts
                    .layout_no_wrap((*label).to_owned(), font.clone(), Color32::WHITE)
                    .size()
                    .x
            })
        })
        .fold(0.0, f32::max);
    egui::vec2((width + padding).max(96.0), button_height(ui))
}

pub(super) fn primary_button(
    ui: &mut egui::Ui,
    text: &str,
    size: egui::Vec2,
    enabled: bool,
) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(
            RichText::new(text)
                .strong()
                .color(theme::accent_text_color(ui.ctx())),
        )
        .corner_radius(CONTROL_RADIUS)
        .min_size(size)
        .fill(theme::settings_colors(ui.ctx()).accent),
    )
}

pub(super) fn secondary_button(ui: &mut egui::Ui, text: &str, size: egui::Vec2) -> egui::Response {
    let colors = theme::settings_colors(ui.ctx());
    ui.add(
        egui::Button::new(RichText::new(text).color(colors.text))
            .corner_radius(CONTROL_RADIUS)
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0, colors.card_border))
            .min_size(size),
    )
}

/// Title at the top of a panel.
/// Title rows share one height so the three panel titles line up, even
/// beside the column picker's icon buttons.
pub(super) fn panel_title(ui: &mut egui::Ui, text: &str) {
    const TITLE_ROW_HEIGHT: f32 = 28.0;
    let colors = theme::settings_colors(ui.ctx());
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), TITLE_ROW_HEIGHT),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(text)
                        .size(PANEL_TITLE_SIZE)
                        .strong()
                        .color(colors.text),
                )
                .truncate(),
            );
        },
    );
}

/// Icon and title of a group of related settings.
pub(super) fn group_title(ui: &mut egui::Ui, icon: SettingsIcon, text: &str) {
    let colors = theme::settings_colors(ui.ctx());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::hover());
        settings_ui::paint_icon(ui.painter(), icon, rect.center(), 16.0, colors.accent);
        ui.add(egui::Label::new(RichText::new(text).strong().color(colors.text)).truncate());
    });
}

/// Secondary explanation; `icon` marks it as a caution or a note.
pub(super) fn hint(ui: &mut egui::Ui, icon: SettingsIcon, color: Color32, text: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 16.0), egui::Sense::hover());
        settings_ui::paint_icon(ui.painter(), icon, rect.center(), 14.0, color);
        ui.add(egui::Label::new(RichText::new(text).size(SECONDARY_SIZE).color(color)).wrap());
    });
}

/// Collapsed "Learn more" block for details that need not stay visible.
pub(super) fn learn_more(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    let colors = theme::settings_colors(ui.ctx());
    egui::CollapsingHeader::new(
        RichText::new(t!("export_listing.learn_more"))
            .size(SECONDARY_SIZE)
            .color(colors.secondary),
    )
    .id_salt(id)
    .icon(crate::ui::disclosure::collapsing_icon)
    .default_open(false)
    .show(ui, add);
}

/// A thin rule between groups inside a panel.
pub(super) fn group_rule(ui: &mut egui::Ui) {
    ui.add_space(6.0);
    let color = theme::settings_colors(ui.ctx()).card_border;
    let x = ui.available_rect_before_wrap().x_range();
    let y = ui.cursor().top();
    ui.painter().hline(x, y, Stroke::new(1.0, color));
    ui.add_space(8.0);
}
