use crate::domain::window_effects::Effect;
use crate::ui::theme;
use eframe::egui::{self, Color32};

pub(crate) struct TabBackgrounds {
    pub inactive: Color32,
    pub hover: Color32,
    active: Color32,
    outline: Option<Color32>,
    corners: egui::CornerRadius,
}

impl TabBackgrounds {
    pub fn main(ui: &egui::Ui) -> Self {
        Self::new(ui, Color32::from_gray(243), 8)
    }

    pub fn panel(ui: &egui::Ui) -> Self {
        Self::new(ui, Color32::WHITE, 7)
    }

    fn new(ui: &egui::Ui, light: Color32, radius: u8) -> Self {
        let ctx = ui.ctx();
        let dark = ui.visuals().dark_mode;
        let active = theme::palette::surface(ctx, if dark { theme::COLOR_DARK_BG } else { light });
        let (inactive, hover, outline) = if theme::effects::current(ctx).kind == Effect::Off {
            let hover = theme::palette::hover(ctx, Color32::from_gray(if dark { 52 } else { 216 }));
            (theme::effects::tab_strip(ui), hover, None)
        } else {
            let hover = if dark {
                theme::color_dark_hover()
            } else {
                theme::color_hover()
            };
            let outline = theme::text_color(ctx).gamma_multiply(0.22);
            (Color32::TRANSPARENT, hover, Some(outline))
        };
        Self {
            inactive,
            hover,
            active,
            outline,
            corners: egui::CornerRadius {
                nw: radius,
                ne: radius,
                sw: 0,
                se: 0,
            },
        }
    }

    pub fn paint(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        response: &egui::Response,
        selected: bool,
        drag_hovering: bool,
        is_item_dragging: bool,
    ) {
        // The strip already carries the navigation (or file panel) tint. Open
        // the selected tab into that surface by clipping away its bottom edge.
        let fill = if drag_hovering {
            Color32::from_rgba_unmultiplied(60, 130, 220, 90)
        } else if self.outline.is_some()
            && !is_item_dragging
            && (response.dragged_by(egui::PointerButton::Primary)
                || response.drag_stopped_by(egui::PointerButton::Primary))
        {
            // The preview is still drawn above its neighbors on the release frame.
            self.active
        } else if selected {
            if let Some(color) = self.outline {
                let mut edge = rect.shrink(1.0);
                edge.max.y = rect.bottom() + 2.0;
                // Reordering translates shapes horizontally, but not their clip.
                let clip = ui.clip_rect().with_max_y(rect.bottom());
                ui.painter().with_clip_rect(clip).rect_stroke(
                    edge,
                    self.corners,
                    egui::Stroke::new(1.0, color),
                    egui::StrokeKind::Inside,
                );
                return;
            }
            self.active
        } else if response.hovered() {
            self.hover
        } else {
            self.inactive
        };
        if fill == Color32::TRANSPARENT {
            return;
        }
        ui.painter().rect_filled(rect, self.corners, fill);
        if fill.is_opaque() {
            let body_top = (rect.top() + f32::from(self.corners.nw) - 1.0).min(rect.bottom());
            let body = egui::Rect::from_min_max(egui::pos2(rect.left(), body_top), rect.max);
            ui.painter().rect_filled(body, 0.0, fill);
        }
    }
}
