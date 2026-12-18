//! This PC cards: drive icon and name, usage bar, a health warning when the
//! drive reports one, and its free and total space (red when the drive is
//! nearly full).
//! Saved network locations get the same card without the capacity lines.

use super::*;
use crate::ui::components::settings_ui::{paint_icon, SettingsIcon};
use crate::ui::theme;
use mtt_search_protocol::DriveHealthState;
use rust_i18n::t;

const PADDING_X: f32 = 14.0;
const PADDING_Y: f32 = 12.0;
const ICON_SIZE: f32 = 20.0;
const ICON_GAP: f32 = 10.0;
const NAME_SIZE: f32 = 14.0;
const DETAIL_SIZE: f32 = 13.0;
const NAME_GAP: f32 = 10.0;
const BAR_HEIGHT: f32 = 6.0;
const BAR_GAP: f32 = 8.0;
const HEALTH_ICON_SIZE: f32 = 18.0;
const HEALTH_GAP: f32 = 4.0;
/// Corner radius of a card; the grid's selection ring follows it.
pub(crate) const CARD_RADIUS: f32 = 8.0;
/// Card width per grid zoom step: twice the thumbnail size.
const WIDTH_PER_THUMBNAIL: f32 = 2.0;
const MIN_CARD_WIDTH: f32 = 200.0;

fn text_height(ui: &egui::Ui, size: f32) -> f32 {
    ui.painter()
        .layout_no_wrap(
            "Ag".to_owned(),
            egui::FontId::proportional(size),
            egui::Color32::WHITE,
        )
        .size()
        .y
}

/// Size of every This PC card at the grid's `thumbnail_size`: the width
/// follows the zoom, the height fits the tallest card (one with a health
/// warning) so rows stay even.
pub(crate) fn drive_card_size(ui: &egui::Ui, thumbnail_size: f32) -> egui::Vec2 {
    let name_row = ICON_SIZE.max(text_height(ui, NAME_SIZE));
    let height = PADDING_Y
        + name_row
        + NAME_GAP
        + BAR_HEIGHT
        + BAR_GAP
        + HEALTH_ICON_SIZE
        + HEALTH_GAP
        + text_height(ui, DETAIL_SIZE)
        + PADDING_Y;
    egui::vec2(
        (thumbnail_size * WIDTH_PER_THUMBNAIL).max(MIN_CARD_WIDTH),
        height,
    )
}

/// Renders a drive card (This PC).
pub(super) fn render_drive_slot<O: ItemSlotOperations>(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    ctx: &mut ItemSlotContext,
    ops: &mut O,
    drive_info: &crate::domain::file_entry::DriveInfo,
) {
    let icon = ctx.icon_loader.get_or_load_drive_icon(
        ui.ctx(),
        crate::domain::icon_area::IconArea::ListPlaces,
        &ctx.item.path.to_string_lossy(),
    );
    let content = paint_card_and_title(ui, rect, ctx, ops, icon, SettingsIcon::Drive);
    let mut y = content.top();

    let ratio = theme::drive_usage_ratio(drive_info.total_space, drive_info.free_space);
    if let Some(ratio) = ratio {
        paint_usage_bar(ui, content, y, ratio);
    }
    y += BAR_HEIGHT + BAR_GAP;

    let health = drive_info
        .health
        .as_ref()
        .map(|snapshot| &snapshot.health_state);
    let colors = theme::settings_colors(ui.ctx());
    let health_color = match health {
        Some(DriveHealthState::Warning) => Some(colors.warning),
        Some(DriveHealthState::Critical) => Some(colors.error),
        _ => None,
    };
    if let Some(color) = health_color {
        let center = egui::pos2(
            content.left() + HEALTH_ICON_SIZE / 2.0,
            y + HEALTH_ICON_SIZE / 2.0,
        );
        paint_icon(
            ui.painter(),
            SettingsIcon::Warning,
            center,
            HEALTH_ICON_SIZE,
            color,
        );
        y += HEALTH_ICON_SIZE + HEALTH_GAP;
    }

    if drive_info.total_space > 0 {
        let nearly_full = ratio.is_some_and(|ratio| ratio > theme::DRIVE_USAGE_CRITICAL_RATIO);
        let color = match ratio {
            Some(ratio) if nearly_full => theme::drive_usage_color(ui.ctx(), ratio),
            _ => theme::secondary_text_color(ui.ctx()),
        };
        let free_rect = egui::Rect::from_min_size(
            egui::pos2(content.left(), y),
            egui::vec2(content.width(), text_height(ui, DETAIL_SIZE)),
        );
        put_left(
            ui,
            free_rect,
            egui::Label::new(
                egui::RichText::new(free_text(drive_info))
                    .size(DETAIL_SIZE)
                    .color(color),
            )
            .selectable(false)
            .truncate(),
        );
    }
}

/// Renders a saved network location in This PC: the card's icon and name.
pub(super) fn render_location_card<O: ItemSlotOperations>(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    ctx: &mut ItemSlotContext,
    ops: &mut O,
) {
    // Network icons are loaded asynchronously and shared with the sidebar.
    let icon = ctx
        .icon_loader
        .get_or_load_network_location_icon(ui.ctx(), crate::domain::icon_area::IconArea::ListPlaces)
        .or_else(|| ctx.icon_loader.folder_icon().cloned());
    paint_card_and_title(ui, rect, ctx, ops, icon, SettingsIcon::Folder);
}

/// "272.4 GB free of 930.4 GB", in TB when the drive holds 1000 GB or more.
fn free_text(drive_info: &crate::domain::file_entry::DriveInfo) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let free_gb = drive_info.free_space as f64 / GB;
    let total_gb = drive_info.total_space as f64 / GB;
    let (scale, unit) = if total_gb >= 1000.0 {
        (1024.0, "TB")
    } else {
        (1.0, "GB")
    };
    t!(
        "drive_slot.free_of",
        free_val = format!("{:.1}", free_gb / scale),
        free_unit = unit,
        total_val = format!("{:.1}", total_gb / scale),
        total_unit = unit
    )
    .to_string()
}

/// Card surface, icon and name (or the rename field); returns the area left
/// under the title row.
fn paint_card_and_title<O: ItemSlotOperations>(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    ctx: &mut ItemSlotContext,
    ops: &mut O,
    icon: Option<egui::TextureHandle>,
    symbol: SettingsIcon,
) -> egui::Rect {
    let colors = theme::settings_colors(ui.ctx());
    ui.painter()
        .rect_filled(rect, CARD_RADIUS, colors.icon_tile);
    let content = rect.shrink2(egui::vec2(PADDING_X, PADDING_Y));
    let name_row = ICON_SIZE.max(text_height(ui, NAME_SIZE));

    let icon_rect = egui::Rect::from_min_size(
        content.min + egui::vec2(0.0, (name_row - ICON_SIZE) / 2.0),
        egui::Vec2::splat(ICON_SIZE),
    );
    let visual_icon_rect = scaled_visual_rect(icon_rect, ctx.hover_scale);
    // Items cut to the clipboard are drawn dimmed, as elsewhere in the grid.
    let opacity = crate::ui::clipboard_feedback::icon_opacity(ui.ctx(), &ctx.item.path);
    match &icon {
        Some(texture) => paint_texture_fit(ui, texture, visual_icon_rect, opacity),
        None => paint_icon(
            ui.painter(),
            symbol,
            visual_icon_rect.center(),
            ICON_SIZE,
            colors.text.gamma_multiply(opacity),
        ),
    }
    ctx.drawn.icon = icon;

    let name_rect = egui::Rect::from_min_max(
        egui::pos2(icon_rect.right() + ICON_GAP, content.top()),
        egui::pos2(content.right(), content.top() + name_row),
    );
    ctx.rename_name_rect = Some(name_rect);
    if ctx.is_renaming {
        render_rename_field(ui, ctx, ops, name_rect);
    } else {
        // Let the enclosing card handle selection and click-to-rename.
        put_left(
            ui,
            name_rect,
            egui::Label::new(
                egui::RichText::new(super::display_name_for_item(ctx.item).as_ref())
                    .size(NAME_SIZE)
                    .strong()
                    .color(colors.text),
            )
            .selectable(false)
            .truncate(),
        );
    }

    egui::Rect::from_min_max(
        egui::pos2(content.left(), content.top() + name_row + NAME_GAP),
        content.max,
    )
}

/// Adds `widget` in `rect`, aligned left and centred vertically (`ui.put`
/// would centre it).
fn put_left(ui: &mut egui::Ui, rect: egui::Rect, widget: impl egui::Widget) {
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| ui.add(widget),
    );
}

fn paint_texture_fit(ui: &egui::Ui, texture: &egui::TextureHandle, area: egui::Rect, opacity: f32) {
    let size = texture.size_vec2();
    if size.x <= 0.0 || size.y <= 0.0 {
        return;
    }
    let scale = (area.width() / size.x).min(area.height() / size.y);
    ui.painter().image(
        texture.id(),
        egui::Rect::from_center_size(area.center(), size * scale),
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE.gamma_multiply(opacity),
    );
}

fn paint_usage_bar(ui: &egui::Ui, content: egui::Rect, top: f32, ratio: f32) {
    let bar = egui::Rect::from_min_size(
        egui::pos2(content.left(), top),
        egui::vec2(content.width(), BAR_HEIGHT),
    );
    let radius = BAR_HEIGHT / 2.0;
    let painter = ui.painter();
    painter.rect_filled(bar, radius, theme::drive_usage_background_color(ui.ctx()));
    if ratio > 0.0 {
        let filled = egui::Rect::from_min_size(
            bar.min,
            egui::vec2((bar.width() * ratio).max(BAR_HEIGHT), BAR_HEIGHT),
        );
        painter.rect_filled(filled, radius, theme::drive_usage_color(ui.ctx(), ratio));
    }
}

fn render_rename_field<O: ItemSlotOperations>(
    ui: &mut egui::Ui,
    ctx: &mut ItemSlotContext,
    ops: &mut O,
    name_rect: egui::Rect,
) {
    let Some(text) = &mut ctx.renaming_text else {
        return;
    };
    let response = ui.put(
        name_rect,
        egui::TextEdit::singleline(&mut **text).id_source("rename_input_drive"),
    );
    let text_menu_active = crate::ui::components::inline_rename::add_text_context_menu(
        ui,
        &response,
        text,
        ctx.focus_rename,
    );

    if ctx.focus_rename {
        response.request_focus();
        if let Some(mut state) =
            egui::widgets::text_edit::TextEditState::load(ui.ctx(), response.id)
        {
            let char_count = text.chars().count();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(char_count),
                )));
            state.store(ui.ctx(), response.id);
        }
    }

    let commit = (response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)))
        || (response.lost_focus() && !text_menu_active.menu_active);
    if commit {
        ops.rename_item(ctx.idx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_widen_with_the_zoom_but_not_below_their_minimum() {
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            let small = drive_card_size(ui, 96.0);
            let large = drive_card_size(ui, 256.0);
            assert_eq!(small.x, MIN_CARD_WIDTH);
            assert_eq!(large.x, 512.0);
            assert_eq!(small.y, large.y);
        });
    }
}
