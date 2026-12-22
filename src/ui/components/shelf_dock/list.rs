//! The expanded dock: the stored items in Name, Source and Size columns.

use super::{paint_text, truncated, ShelfAction};
use crate::app::shelf_state::ShelfItem;
use crate::app::ImageViewerApp;
use crate::infrastructure::windows::formatting::format_size;
use crate::ui::components::settings_ui::{paint_icon, SettingsIcon};
use crate::ui::theme::{self, SettingsColors};
use eframe::egui::{self, Rect, Sense};
use rust_i18n::t;

const COLUMNS_HEIGHT: f32 = 28.0;
const ROW_HEIGHT: f32 = 30.0;
/// Rows the list always has room for, so the dock keeps one comfortable
/// height whether it holds a few items or none.
const MIN_VISIBLE_ROWS: f32 = 7.0;
const PADDING_X: f32 = 16.0;
const ICON_SIZE: f32 = 18.0;
const SIZE_WIDTH: f32 = 96.0;
const ACTION_WIDTH: f32 = 44.0;
/// Share of the text columns given to the name.
const NAME_SHARE: f32 = 0.55;
const FONT_SIZE: f32 = 13.0;

/// Where each column starts and ends across a row.
struct Columns {
    name: Rect,
    source: Rect,
    size: Rect,
    action: Rect,
}

impl Columns {
    fn new(row: Rect) -> Self {
        let action = Rect::from_min_max(egui::pos2(row.right() - ACTION_WIDTH, row.top()), row.max);
        let size = Rect::from_min_max(
            egui::pos2(action.left() - SIZE_WIDTH, row.top()),
            egui::pos2(action.left() - 12.0, row.bottom()),
        );
        let text_left = row.left() + PADDING_X;
        let text_width = (size.left() - 16.0 - text_left).max(0.0);
        let split = text_left + text_width * NAME_SHARE;
        Self {
            name: Rect::from_min_max(
                egui::pos2(text_left, row.top()),
                egui::pos2(split - 12.0, row.bottom()),
            ),
            source: Rect::from_min_max(
                egui::pos2(split, row.top()),
                egui::pos2(size.left() - 16.0, row.bottom()),
            ),
            size,
            action,
        }
    }
}

pub(super) fn render(
    app: &mut ImageViewerApp,
    ui: &mut egui::Ui,
    dragging_in: bool,
    max_height: f32,
) -> Option<ShelfAction> {
    let colors = theme::settings_colors(ui.ctx());
    let count = app.shelf.len();
    // At least a few rows tall, growing with the items up to the dock's
    // share of the file area, then scrolling.
    let height =
        (ROW_HEIGHT * MIN_VISIBLE_ROWS.max(count as f32)).min(max_height.max(ROW_HEIGHT * 3.0));
    column_headings(ui, &colors);
    if count == 0 {
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::hover());
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            t!("shelf.empty"),
            egui::FontId::proportional(FONT_SIZE),
            colors.secondary,
        );
        return None;
    }
    let output = egui::ScrollArea::vertical()
        .id_salt("shelf_dock_rows")
        .min_scrolled_height(height)
        .max_height(height)
        .auto_shrink([false, false])
        .show_rows(ui, ROW_HEIGHT, count, |ui, range| {
            // Only the visible rows are copied out of the shelf.
            let first = range.start;
            let rows: Vec<ShelfItem> = app.shelf.items()[range].to_vec();
            let mut action = None;
            for (offset, item) in rows.iter().enumerate() {
                action = action.or(row(app, ui, first + offset, item, dragging_in, &colors));
            }
            action
        });
    let action = output.inner;
    // Clicking an item gives the list the keyboard, which keeps the file
    // view's shortcuts away: Delete must not delete the files selected in
    // the listing while the user works with the shelf. Pressing outside the
    // list returns the keyboard to the rest of the window.
    let focus_id = ui.id().with("shelf_dock_list_focus");
    let focus = ui.interact(
        output.inner_rect,
        focus_id,
        Sense::focusable_noninteractive(),
    );
    if matches!(action, Some(ShelfAction::Select { .. })) {
        focus.request_focus();
    }
    if action.is_some() {
        return action;
    }
    if focus.has_focus()
        && app
            .shortcuts
            .consume_pressed(crate::app::shortcuts::ShortcutAction::Delete, ui.ctx())
    {
        // Takes the items off the shelf; the files are not touched.
        return Some(ShelfAction::RemoveTargets);
    }
    // egui drops the focus on Escape before this runs.
    if focus.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        return Some(ShelfAction::ClearSelection);
    }
    None
}

fn column_headings(ui: &mut egui::Ui, colors: &SettingsColors) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), COLUMNS_HEIGHT),
        Sense::hover(),
    );
    let columns = Columns::new(rect);
    let font = egui::FontId::proportional(12.5);
    for (cell, label) in [
        (columns.name, t!("shelf.col_name")),
        (columns.source, t!("shelf.col_source")),
    ] {
        let galley = truncated(
            ui,
            label.into_owned(),
            font.clone(),
            colors.secondary,
            cell.width(),
        );
        paint_text(ui, cell, galley);
    }
    ui.painter().text(
        egui::pos2(columns.size.right(), rect.center().y),
        egui::Align2::RIGHT_CENTER,
        t!("shelf.col_size"),
        font,
        colors.secondary,
    );
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        egui::Stroke::new(1.0, colors.card_border),
    );
}

fn row(
    app: &mut ImageViewerApp,
    ui: &mut egui::Ui,
    index: usize,
    item: &ShelfItem,
    dragging_in: bool,
    colors: &SettingsColors,
) -> Option<ShelfAction> {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_HEIGHT),
        Sense::click_and_drag(),
    );
    let columns = Columns::new(rect);
    let remove_rect = Rect::from_center_size(columns.action.center(), egui::Vec2::splat(24.0));
    let remove = ui
        .interact(
            remove_rect,
            ui.id().with(("shelf_remove", &item.path)),
            Sense::click(),
        )
        .on_hover_text(t!("shelf.remove"));
    remove.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, t!("shelf.remove"))
    });
    // One tooltip at a time: the path only away from the remove button.
    let response = if remove.hovered() {
        response
    } else {
        response.on_hover_text(item.path.display().to_string())
    };
    let selected = app.shelf.is_selected(&item.path);
    let name = item.path.file_name().map_or_else(
        || item.path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    // Screen readers hear each row as a selectable item with its name.
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, &name)
    });

    if ui.is_rect_visible(rect) {
        if selected {
            ui.painter()
                .rect_filled(rect, 0.0, theme::selection_color(ui.ctx()));
        } else if (response.hovered() || remove.hovered()) && !dragging_in {
            ui.painter().rect_filled(rect, 0.0, colors.control_hover);
        }
        let ctx = ui.ctx().clone();
        let icon_rect = Rect::from_center_size(
            egui::pos2(columns.name.left() + ICON_SIZE / 2.0, rect.center().y),
            egui::Vec2::splat(ICON_SIZE),
        );
        // The listing's icon loader: the user's icon pack, no blocking load.
        if let Some(icon) =
            app.item_icon_loader
                .get_or_load_icon(&ctx, &item.path, item.is_dir, false)
        {
            ui.painter().image(
                icon.id(),
                icon_rect,
                Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        let font = egui::FontId::proportional(FONT_SIZE);
        // A selected row takes the selection's text colour for contrast.
        let (text, muted) = if selected {
            let color = theme::selection_text_color(ui.ctx());
            (color, color.gamma_multiply(0.8))
        } else {
            (colors.text, colors.secondary)
        };
        let name_cell = Rect::from_min_max(
            egui::pos2(icon_rect.right() + 10.0, rect.top()),
            columns.name.max,
        );
        paint_text(
            ui,
            name_cell,
            truncated(ui, name, font.clone(), text, name_cell.width()),
        );
        let source = item
            .path
            .parent()
            .map(|parent| parent.display().to_string())
            .unwrap_or_default();
        paint_text(
            ui,
            columns.source,
            truncated(ui, source, font.clone(), muted, columns.source.width()),
        );
        let size = item.size.map_or_else(|| "—".to_owned(), format_size);
        ui.painter().text(
            egui::pos2(columns.size.right(), rect.center().y),
            egui::Align2::RIGHT_CENTER,
            size,
            font,
            text,
        );
        let remove_color = if remove.hovered() { text } else { muted };
        if remove.hovered() {
            ui.painter().rect_filled(remove_rect, 4.0, colors.control);
        }
        paint_icon(
            ui.painter(),
            SettingsIcon::Close,
            remove_rect.center(),
            14.0,
            remove_color,
        );
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            egui::Stroke::new(1.0, colors.separator),
        );
    }

    if remove.clicked() {
        return Some(ShelfAction::Remove(item.path.clone()));
    }
    if response.clicked() {
        let modifiers = ui.input(|input| input.modifiers);
        return Some(ShelfAction::Select {
            index,
            ctrl: modifiers.command,
            shift: modifiers.shift,
        });
    }
    // Dragging a selected item takes the whole selection along.
    (!dragging_in && response.drag_started_by(egui::PointerButton::Primary)).then(|| {
        let paths = if selected {
            app.shelf.targets()
        } else {
            vec![item.path.clone()]
        };
        ShelfAction::BeginDrag {
            primary_is_dir: paths.len() == 1 && item.is_dir,
            paths,
        }
    })
}
