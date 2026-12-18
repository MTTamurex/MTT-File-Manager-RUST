//! One square of the compact sidebar: background, icon and the pointer
//! gestures every item shares.

use crate::ui::sidebar::SidebarContext;
use eframe::egui::{self, Color32, Pos2, Rect, Sense};

const CELL_HEIGHT: f32 = 36.0;
pub(crate) const ICON_SIZE: f32 = 20.0;
const INSET: f32 = 4.0;
const RADIUS: f32 = 6.0;
const DROP_STROKE: Color32 = Color32::from_rgb(24, 122, 255);

pub(super) struct Cell {
    pub rect: Rect,
    pub response: egui::Response,
    gestures_allowed: bool,
}

impl Cell {
    /// `selected`: the item is the current location (or its context menu is
    /// open). `drop_target`: dropping dragged items here does something.
    pub(super) fn new(
        ui: &mut egui::Ui,
        ctx: &SidebarContext,
        selected: bool,
        drop_target: bool,
    ) -> Self {
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), CELL_HEIGHT),
            Sense::click(),
        );
        let cell = Self {
            rect,
            response,
            gestures_allowed: !ctx.is_renaming && !ctx.is_item_dragging,
        };
        if ui.is_rect_visible(rect) {
            let pill = rect.shrink2(egui::vec2(INSET, 1.0));
            let painter = ui.painter();
            if drop_target && cell.drop_hovered(ui, ctx) {
                painter.rect_stroke(
                    pill,
                    RADIUS,
                    egui::Stroke::new(2.0, DROP_STROKE),
                    egui::StrokeKind::Inside,
                );
            } else if selected {
                painter.rect_filled(pill, RADIUS, crate::ui::theme::selection_color(ui.ctx()));
            } else if cell.response.hovered() && !ctx.is_item_dragging {
                painter.rect_filled(
                    pill,
                    RADIUS,
                    crate::ui::theme::selection_hover_color(ui.ctx()),
                );
            }
        }
        cell
    }

    /// Where the icon goes; drives put their usage bar below it.
    pub(super) fn icon_rect(&self, shift_up: f32) -> Rect {
        Rect::from_center_size(
            self.rect.center() - egui::vec2(0.0, shift_up),
            egui::Vec2::splat(ICON_SIZE),
        )
    }

    pub(super) fn paint_texture(&self, ui: &egui::Ui, texture: &egui::TextureHandle, area: Rect) {
        if !ui.is_rect_visible(self.rect) {
            return;
        }
        let size = texture.size_vec2();
        let scale = ICON_SIZE / size.x.max(size.y).max(1.0);
        ui.painter().image(
            texture.id(),
            Rect::from_center_size(area.center(), size * scale),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }

    pub(super) fn tooltip(&self, text: &str) {
        if self.gestures_allowed {
            crate::ui::video_overlay::hover_text(&self.response, text);
        }
    }

    pub(super) fn clicked(&self) -> bool {
        self.gestures_allowed && self.response.clicked()
    }

    pub(super) fn middle_clicked(&self) -> bool {
        self.gestures_allowed && self.response.middle_clicked()
    }

    pub(super) fn secondary_clicked(&self) -> bool {
        self.gestures_allowed && self.response.secondary_clicked()
    }

    fn drop_hovered(&self, ui: &egui::Ui, ctx: &SidebarContext) -> bool {
        ctx.is_item_dragging
            && ui
                .input(|input| input.pointer.hover_pos())
                .is_some_and(|pointer| self.rect.contains(pointer))
    }

    /// Dragged items were released over this cell.
    pub(super) fn dropped(&self, ui: &egui::Ui, ctx: &SidebarContext) -> bool {
        !ctx.is_renaming
            && self.drop_hovered(ui, ctx)
            && ui.input(|input| input.pointer.primary_released())
    }
}

/// Name editor opened from an item's context menu: the cell is too narrow, so
/// it floats beside it.
pub(super) fn floating_editor<R>(
    ui: &egui::Ui,
    cell: Rect,
    id: egui::Id,
    add: impl FnOnce(&mut egui::Ui, Rect) -> R,
) -> R {
    const SIZE: egui::Vec2 = egui::vec2(220.0, 26.0);
    egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(Pos2::new(
            cell.right() + 4.0,
            cell.center().y - SIZE.y / 2.0,
        ))
        .show(ui.ctx(), |ui| {
            let rect = Rect::from_min_size(ui.cursor().min, SIZE);
            add(ui, rect)
        })
        .inner
}
