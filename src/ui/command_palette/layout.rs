use crate::ui::theme;
use eframe::egui;

pub(super) const PADDING: f32 = 10.0;
const MAX_WIDTH: f32 = 984.0;
const VIEWPORT_CLEARANCE: f32 = 48.0;

pub(super) struct Layout {
    pub header: egui::Rect,
    pub search: egui::Rect,
    pub categories: egui::Rect,
    pub body: egui::Rect,
    pub footer: egui::Rect,
}

impl Layout {
    pub(super) fn allocate(ui: &mut egui::Ui) -> Self {
        let viewport = ui.ctx().viewport_rect().size();
        let body_line = ui.text_style_height(&egui::TextStyle::Body);
        let heading_line = ui.text_style_height(&egui::TextStyle::Heading);
        let compact = viewport.y < (340.0_f32).max(body_line * 13.0);
        let width = (viewport.x - VIEWPORT_CLEARANCE).max(viewport.x * 0.85);
        let clearance_y = if compact { 16.0 } else { VIEWPORT_CLEARANCE };
        let available_height = (viewport.y - clearance_y).max(viewport.y * 0.85);
        let (header, search, categories, footer, gap) = if compact {
            (
                (heading_line + 10.0).max(34.0),
                (body_line + 10.0).max(32.0),
                (body_line + 10.0).max(28.0),
                (body_line + 14.0).max(34.0),
                2.0,
            )
        } else {
            (
                (heading_line + 16.0).max(42.0),
                (body_line + 16.0).max(38.0),
                (body_line + 12.0).max(30.0),
                (body_line + 18.0).max(40.0),
                4.0,
            )
        };
        let chrome = header + search + categories + footer + gap * 2.0;
        let height = (chrome + (body_line * 24.0).max(404.0)).min(available_height);
        let (bounds, _) = ui.allocate_exact_size(
            egui::vec2(width.min(MAX_WIDTH), height),
            egui::Sense::hover(),
        );
        let row = |top, height| {
            egui::Rect::from_min_size(
                egui::pos2(bounds.left(), top),
                egui::vec2(bounds.width(), height),
            )
        };
        let header = row(bounds.top(), header);
        let search = row(header.bottom(), search);
        let categories = row(search.bottom() + gap, categories);
        let footer = row(bounds.bottom() - footer, footer);
        let top = categories.bottom() + gap;
        let body = row(top, (footer.top() - top).max(0.0));
        Self {
            header,
            search,
            categories,
            body,
            footer,
        }
    }
}

pub(super) fn panels(
    ui: &egui::Ui,
    body: egui::Rect,
    details_hidden: bool,
) -> (egui::Rect, Option<egui::Rect>) {
    let colors = theme::settings_colors(ui.ctx());
    ui.painter().rect_filled(body, 0.0, colors.content);
    let mut list = body;
    let details = (!details_hidden).then(|| {
        let mut details = body;
        let body_line = ui.text_style_height(&egui::TextStyle::Body);
        if body.width() >= (600.0_f32).max(body_line * 27.0) {
            details.min.x = body.right() - (body.width() * 0.33).clamp(240.0, 336.0);
            list.max.x = details.left();
        } else {
            let list_ratio = if body.height() < body_line * 5.0 {
                0.65
            } else {
                0.53
            };
            details.min.y = body.top() + body.height() * list_ratio;
            list.max.y = details.top();
        }
        ui.painter().rect_filled(details, 0.0, colors.card);
        line(ui, list.right_bottom(), details.left_top());
        details
    });
    line(ui, body.left_top(), body.right_top());
    line(ui, body.left_bottom(), body.right_bottom());
    (list, details)
}

pub(super) fn line(ui: &egui::Ui, start: egui::Pos2, end: egui::Pos2) {
    ui.painter().line_segment(
        [start, end],
        egui::Stroke::new(1.0, theme::settings_colors(ui.ctx()).separator),
    );
}

pub(super) fn region(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id: &str,
    layout: egui::Layout,
) -> egui::Ui {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(layout),
    );
    child.set_clip_rect(ui.clip_rect().intersect(rect));
    child
}

pub(super) fn scroll(ui: &mut egui::Ui, id: &str) -> egui::ScrollArea {
    let style = &mut ui.spacing_mut().scroll;
    if style.floating {
        style.floating_allocated_width = style.bar_width + 3.0;
    }
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
}
