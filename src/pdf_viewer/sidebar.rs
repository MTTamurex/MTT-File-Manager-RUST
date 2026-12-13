//! Pages panel: a compact header and a virtualized list of page thumbnails,
//! with the current page marked by the selection surface.

use crate::ui::components::settings_ui::{self, paint_icon, SettingsIcon, ToolButton};
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

use super::viewer_app::PdfViewerApp;
use super::virtual_layout::VariableRows;

const THUMB_MAX_W: f32 = 120.0;
const THUMB_MAX_H: f32 = 170.0;
/// Room above the thumbnail inside its slot.
const SLOT_PADDING: f32 = 6.0;
/// Thumbnail-to-number gap plus the number row and the room below it.
const NUMBER_AREA: f32 = 26.0;
const SLOT_GAP: f32 = 8.0;
const SLOT_RADIUS: f32 = 6.0;
const HEADER_ICON_SIZE: f32 = 16.0;

impl PdfViewerApp {
    pub(super) fn show_sidebar(&mut self, root_ui: &mut egui::Ui) {
        let ctx = root_ui.ctx().clone();
        let colors = theme::settings_colors(&ctx);
        let panel = egui::Panel::left("pdf_thumbnail_sidebar")
            .resizable(true)
            .default_size(180.0)
            .size_range(150.0..=240.0)
            .frame(
                egui::Frame::new()
                    .fill(colors.sidebar)
                    .inner_margin(egui::Margin::symmetric(8, 4)),
            )
            .show(root_ui, |ui| {
                self.sidebar_header(ui);
                let header = ui.min_rect();
                ui.painter().hline(
                    header.x_range(),
                    header.bottom() + 4.0,
                    egui::Stroke::new(1.0, colors.card_border),
                );
                ui.add_space(8.0);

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
                    if let Some(offset) = rows
                        .centered_scroll_offset(self.current_page as usize, ui.available_height())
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

                let inner = ui.max_rect();
                ui.painter().vline(
                    inner.max.x + 8.0,
                    inner.y_range().expand(4.0),
                    egui::Stroke::new(1.0, colors.card_border),
                );
            });

        if ctx.input(|input| input.pointer.any_pressed()) {
            self.thumbnail_keyboard_focus = panel.response.contains_pointer();
        }
    }

    /// Icon and title on the left, the hide button on the right.
    fn sidebar_header(&mut self, ui: &mut egui::Ui) {
        let colors = theme::settings_colors(ui.ctx());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (icon_rect, _) =
                ui.allocate_exact_size(egui::Vec2::splat(HEADER_ICON_SIZE), egui::Sense::hover());
            paint_icon(
                ui.painter(),
                SettingsIcon::Layers,
                icon_rect.center(),
                HEADER_ICON_SIZE,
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
                if ToolButton::new(SettingsIcon::Sidebar, &t!("pdfviewer.sidebar_hide"))
                    .show(ui)
                    .clicked()
                {
                    self.sidebar_visible = false;
                }
            });
        });
    }

    /// One slot: the thumbnail with its page number below, all clickable.
    /// Every slot keeps its size; only its surface marks the current page.
    fn show_thumbnail_item(&mut self, ui: &mut egui::Ui, idx: u32) {
        let colors = theme::settings_colors(ui.ctx());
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
        if !ui.is_rect_visible(slot) {
            return;
        }

        let painter = ui.painter();
        if is_current {
            painter.rect(
                slot,
                SLOT_RADIUS,
                settings_ui::accent_tint(ui.ctx()),
                egui::Stroke::new(1.0, colors.accent),
                egui::StrokeKind::Inside,
            );
        } else if response.hovered() {
            painter.rect_filled(slot, SLOT_RADIUS, colors.control);
        }

        let thumb = egui::Rect::from_min_size(
            egui::pos2(slot.center().x - display_w / 2.0, slot.top() + SLOT_PADDING),
            egui::vec2(display_w, display_h),
        );
        if let Some(thumbnail) = self.thumbnail_textures.get(&idx) {
            painter.rect_filled(thumb, 0.0, egui::Color32::WHITE);
            Self::paint_page(painter, thumb, thumbnail.texture.id(), self.rotation);
        } else {
            painter.rect_filled(thumb, 0.0, colors.control);
            let status = if self.thumbnail_failed.contains(&idx) {
                t!("pdfviewer.thumbnail_unavailable")
            } else {
                t!("pdfviewer.thumbnail_loading")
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

        let number_color = if is_current {
            colors.accent
        } else {
            colors.secondary
        };
        painter.text(
            egui::pos2(slot.center().x, thumb.bottom() + NUMBER_AREA / 2.0),
            egui::Align2::CENTER_CENTER,
            (idx + 1).to_string(),
            egui::TextStyle::Body.resolve(ui.style()),
            number_color,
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

fn slot_height(thumbnail_height: f32) -> f32 {
    SLOT_PADDING + thumbnail_height + NUMBER_AREA
}
