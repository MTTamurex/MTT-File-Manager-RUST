//! Pages panel: a compact header and a virtualized list of page thumbnails,
//! with the current page marked by the selection surface.

use eframe::egui;

use super::viewer_app::PdfViewerApp;
use crate::document_viewer::virtual_layout::VariableRows;
use crate::document_viewer::{self, slot_height, Thumbnail, SLOT_GAP, THUMB_MAX_H, THUMB_MAX_W};

impl PdfViewerApp {
    pub(super) fn show_sidebar(&mut self, root_ui: &mut egui::Ui) {
        let ctx = root_ui.ctx().clone();
        let panel = document_viewer::sidebar(root_ui, "pdf_thumbnail_sidebar", |ui, hide| {
            if hide {
                self.sidebar_visible = false;
            }
            let rows = self.thumbnail_rows.take().unwrap_or_else(|| {
                VariableRows::new(
                    (0..self.total_pages).map(|idx| {
                        let (_, display_h, _, _) = self.thumbnail_sizes(idx);
                        slot_height(display_h)
                    }),
                    SLOT_GAP,
                )
            });
            let mut scroll_area = egui::ScrollArea::vertical().auto_shrink([false, false]);
            let pointer_over_sidebar = ui.rect_contains_pointer(ui.max_rect());
            let manual_sidebar_navigation = pointer_over_sidebar
                && ui.input(|input| {
                    input.smooth_scroll_delta().y.abs() > f32::EPSILON
                        || input.pointer.primary_down()
                });
            if manual_sidebar_navigation {
                self.last_sidebar_scrolled_page = Some(self.current_page);
                self.thumbnail_keyboard_focus = true;
            }
            if self.current_page < self.total_pages
                && self.last_sidebar_scrolled_page != Some(self.current_page)
            {
                let viewport_height = ui.available_height();
                if let Some(offset) =
                    rows.centered_scroll_offset(self.current_page as usize, ui.available_height())
                {
                    let offset = offset.min((rows.total_height() - viewport_height).max(0.0));
                    let target_viewport = egui::Rect::from_min_max(
                        egui::pos2(0.0, offset),
                        egui::pos2(ui.available_width(), offset + viewport_height),
                    );
                    let landing_rows = rows.visible_range(target_viewport, 0);
                    for row in rows.visible_range(target_viewport, 1) {
                        let (_, _, render_w, render_h) = self.thumbnail_sizes(row as u32);
                        self.submit_thumbnail(row as u32, render_w, render_h);
                    }
                    let landing_ready = landing_rows.clone().all(|row| {
                        let page_idx = row as u32;
                        self.thumbnail_textures.contains_key(&page_idx)
                            || self.thumbnail_failed.contains(&page_idx)
                    });
                    if landing_ready {
                        scroll_area = scroll_area.vertical_scroll_offset(offset);
                        self.last_sidebar_scrolled_page = Some(self.current_page);
                    }
                }
            }

            scroll_area.show_viewport(ui, |ui, viewport| {
                let content_width = viewport.width();
                ui.set_min_size(egui::vec2(content_width, rows.total_height()));
                let origin = ui.max_rect().min;

                for row in rows.visible_range(viewport, 1) {
                    let Some(top) = rows.top(row) else { continue };
                    let Some(height) = rows.height(row) else {
                        continue;
                    };
                    let rect = egui::Rect::from_min_size(
                        origin + egui::vec2(0.0, top),
                        egui::vec2(content_width, height),
                    );
                    let mut row_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(("pdf_thumbnail_row", row))
                            .max_rect(rect)
                            .layout(egui::Layout::top_down(egui::Align::Center)),
                    );
                    self.show_thumbnail_item(&mut row_ui, row as u32);
                }
            });
            self.thumbnail_rows = Some(rows);
        });

        if ctx.input(|input| input.pointer.any_pressed()) {
            self.thumbnail_keyboard_focus = panel.contains_pointer();
        }
    }

    /// One slot: the thumbnail with its page number below, all clickable.
    /// Every slot keeps its size; only its surface marks the current page.
    fn show_thumbnail_item(&mut self, ui: &mut egui::Ui, idx: u32) {
        let is_current = idx == self.current_page;
        let (display_w, display_h, render_w, render_h) = self.thumbnail_sizes(idx);
        self.submit_thumbnail(idx, render_w, render_h);

        let slot = ui.max_rect();
        let response = ui.interact(
            slot,
            ui.id().with(("pdf_thumbnail", idx)),
            egui::Sense::click(),
        );
        if response.clicked() {
            self.thumbnail_keyboard_focus = true;
            self.go_to_page(idx);
        }
        let thumbnail = if let Some(thumbnail) = self.thumbnail_textures.get(&idx) {
            Thumbnail::Image(thumbnail.texture.id())
        } else if self.thumbnail_failed.contains(&idx) {
            Thumbnail::Unavailable
        } else {
            Thumbnail::Loading
        };
        document_viewer::paint_thumbnail(
            ui,
            &response,
            idx as usize,
            is_current,
            egui::vec2(display_w, display_h),
            thumbnail,
            |painter, rect, texture| Self::paint_page(painter, rect, texture, self.rotation),
        );
    }

    fn thumbnail_sizes(&self, page_idx: u32) -> (f32, f32, u32, u32) {
        let (natural_w, natural_h) = self.page_sizes[page_idx as usize];
        let (rotated_w, rotated_h) = if !self.rotation.is_multiple_of(180) {
            (natural_h, natural_w)
        } else {
            (natural_w, natural_h)
        };
        let scale = (THUMB_MAX_W / rotated_w).min(THUMB_MAX_H / rotated_h);
        let display_w = (rotated_w * scale).max(1.0);
        let display_h = (rotated_h * scale).max(1.0);
        let render_w = (natural_w * scale).max(1.0) as u32;
        let render_h = (natural_h * scale).max(1.0) as u32;
        (display_w, display_h, render_w, render_h)
    }
}
