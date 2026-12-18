//! Main values of an item: one large figure with its caption, or a few small
//! value tiles laid out in as many columns as the width allows.

use super::style::{
    self, CAPTION_SIZE, HERO_SIZE, HERO_UNIT_SIZE, RADIUS, TILE_GAP, TILE_MIN_WIDTH,
    TILE_VALUE_SIZE,
};
use crate::ui::components::settings_ui::{paint_icon, SettingsIcon};
use eframe::egui::{self, Color32, RichText};

const TILE_PADDING_X: i8 = 12;
const TILE_PADDING_Y: i8 = 8;
const TILE_ICON_SIZE: f32 = 18.0;
const CAPTION_GAP: f32 = 8.0;

/// A formatted figure such as "1.74 GB" split into number and unit, so the
/// unit can be set smaller. Text that does not start with a digit is kept whole.
fn split_unit(value: &str) -> (&str, Option<&str>) {
    match value.rsplit_once(' ') {
        Some((number, unit))
            if number.starts_with(|c: char| c.is_ascii_digit())
                && !unit.is_empty()
                && !unit.starts_with(|c: char| c.is_ascii_digit()) =>
        {
            (number, Some(unit))
        }
        _ => (value, None),
    }
}

/// Large figure on the left and its caption on the right, on one baseline.
pub(crate) fn hero(ui: &mut egui::Ui, value: &str, caption: &str) {
    let colors = style::colors(ui.ctx());
    let (number, unit) = split_unit(value);
    // States such as "Calculating..." stand in for the figure at a calmer size.
    let is_figure = number.starts_with(|c: char| c.is_ascii_digit());
    let (size, color) = if is_figure {
        (HERO_SIZE, colors.text)
    } else {
        (TILE_VALUE_SIZE, colors.secondary)
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(
        number,
        0.0,
        egui::TextFormat {
            font_id: egui::FontId::proportional(size),
            color,
            valign: egui::Align::BOTTOM,
            ..Default::default()
        },
    );
    if let Some(unit) = unit {
        job.append(
            unit,
            5.0,
            egui::TextFormat {
                font_id: egui::FontId::proportional(HERO_UNIT_SIZE),
                color: colors.text,
                valign: egui::Align::BOTTOM,
                ..Default::default()
            },
        );
    }
    // One row as tall as the figure, caption on its bottom-right corner.
    let width = ui.available_width();
    let caption = ui.painter().layout_no_wrap(
        caption.to_owned(),
        egui::FontId::proportional(CAPTION_SIZE),
        colors.secondary,
    );
    let caption_size = caption.size();
    job.wrap.max_width = (width - caption_size.x - CAPTION_GAP).max(1.0);
    let figure = ui.painter().layout_job(job);
    let height = figure.size().y.max(caption_size.y);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let figure_rect = egui::Rect::from_min_size(
        rect.left_bottom() - egui::vec2(0.0, figure.size().y),
        figure.size(),
    );
    ui.put(figure_rect, egui::Label::new(figure));
    if ui.is_rect_visible(rect) {
        // Lift the caption to the figure's baseline rather than its descent.
        let baseline_lift = if is_figure { 3.0 } else { 0.0 };
        let caption_pos = rect.right_bottom() - caption_size - egui::vec2(0.0, baseline_lift);
        ui.painter().galley(caption_pos, caption, colors.secondary);
    }
}

/// Secondary line under a figure (state notes, free space).
pub(crate) fn note(ui: &mut egui::Ui, text: &str) {
    let color = style::colors(ui.ctx()).secondary;
    ui.add(egui::Label::new(RichText::new(text).size(CAPTION_SIZE).color(color)).wrap());
}

/// Two notes on one line, the second right-aligned.
pub(crate) fn note_pair(ui: &mut egui::Ui, left: &str, right: &str) {
    let color = style::colors(ui.ctx()).secondary;
    ui.horizontal(|ui| {
        ui.label(RichText::new(left).size(CAPTION_SIZE).color(color));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::Label::new(RichText::new(right).size(CAPTION_SIZE).color(color)).truncate(),
            );
        });
    });
}

pub(crate) struct Tile {
    pub value: String,
    pub caption: String,
    /// Icon before the value, and the colour of both.
    pub icon: Option<(SettingsIcon, Color32)>,
}

impl Tile {
    pub(crate) fn new(value: impl Into<String>, caption: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            caption: caption.into(),
            icon: None,
        }
    }

    pub(crate) fn with_icon(mut self, icon: SettingsIcon, color: Color32) -> Self {
        self.icon = Some((icon, color));
        self
    }
}

/// Number of columns for `count` tiles of at least `TILE_MIN_WIDTH`.
fn column_count(available: f32, count: usize, max_columns: usize) -> usize {
    let fit = ((available + TILE_GAP) / (TILE_MIN_WIDTH + TILE_GAP)).floor() as usize;
    fit.clamp(1, count.min(max_columns).max(1))
}

/// Tiles in rows of up to `max_columns`, fewer when the panel is narrow.
pub(crate) fn tiles(ui: &mut egui::Ui, tiles: &[Tile], max_columns: usize) {
    if tiles.is_empty() {
        return;
    }
    let available = ui.available_width();
    let columns = column_count(available, tiles.len(), max_columns);
    let width = (available - TILE_GAP * (columns - 1) as f32) / columns as f32;
    for (index, row) in tiles.chunks(columns).enumerate() {
        if index > 0 {
            ui.add_space(TILE_GAP);
        }
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = TILE_GAP;
            for item in row {
                tile(ui, item, width);
            }
        });
    }
}

fn tile(ui: &mut egui::Ui, tile: &Tile, width: f32) {
    let colors = style::colors(ui.ctx());
    let inner_width = (width - 2.0 * f32::from(TILE_PADDING_X)).max(1.0);
    egui::Frame::new()
        .fill(colors.tile)
        .corner_radius(RADIUS)
        .inner_margin(egui::Margin::symmetric(TILE_PADDING_X, TILE_PADDING_Y))
        .show(ui, |ui| {
            // The frame inherits the row's left-to-right layout.
            ui.set_width(inner_width);
            ui.vertical(|ui| tile_contents(ui, tile, &colors));
        });
}

fn tile_contents(ui: &mut egui::Ui, tile: &Tile, colors: &style::Colors) {
    ui.spacing_mut().item_spacing.y = 2.0;
    let value_color = tile.icon.map_or(colors.text, |(_, color)| color);
    let value = egui::Label::new(
        RichText::new(&tile.value)
            .size(TILE_VALUE_SIZE)
            .strong()
            .color(value_color),
    )
    .wrap();
    match tile.icon {
        Some((icon, color)) => {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (rect, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(TILE_ICON_SIZE), egui::Sense::hover());
                paint_icon(ui.painter(), icon, rect.center(), TILE_ICON_SIZE, color);
                ui.add(value);
            });
        }
        None => {
            ui.add(value);
        }
    }
    ui.add(
        egui::Label::new(
            RichText::new(&tile.caption)
                .size(CAPTION_SIZE)
                .color(colors.secondary),
        )
        .truncate(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_formatted_sizes_but_keeps_plain_text_whole() {
        assert_eq!(split_unit("1.74 GB"), ("1.74", Some("GB")));
        assert_eq!(split_unit("512 bytes"), ("512", Some("bytes")));
        assert_eq!(split_unit("Calculating..."), ("Calculating...", None));
        assert_eq!(split_unit("1920 × 960"), ("1920 × 960", None));
    }

    #[test]
    fn tiles_wrap_to_fewer_columns_when_narrow() {
        assert_eq!(column_count(250.0, 3, 3), 2);
        assert_eq!(column_count(400.0, 3, 3), 3);
        assert_eq!(column_count(500.0, 4, 2), 2);
        assert_eq!(column_count(60.0, 3, 3), 1);
    }

    #[test]
    fn tiles_never_overflow_the_available_width() {
        let ctx = crate::ui::components::settings_ui::context_with_icon_font();
        for width in [250.0, 330.0, 500.0] {
            let mut right = 0.0;
            let mut limit = 0.0;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 400.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    limit = ui.max_rect().right();
                    let items = [
                        Tile::new("1.74 GB", "Size"),
                        Tile::new("01:34:45", "Duration"),
                        Tile::new("1920 × 960", "Resolution (px)"),
                    ];
                    tiles(ui, &items, 3);
                    right = ui.min_rect().right();
                },
            );
            assert!(right <= limit + 0.5, "width {width}: {right} > {limit}");
        }
    }
}
