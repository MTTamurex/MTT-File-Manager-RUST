use eframe::egui;

use super::search::search_bounds_to_rect;
use super::{DocxViewerApp, ZoomMode};
use crate::document_viewer::virtual_layout::{PageGeometry, PageRows};
use crate::document_viewer::{self, MAX_ZOOM, MIN_ZOOM};

const PAGE_CACHE_RADIUS: usize = 2;
const PAGE_CACHE_BUDGET: usize = 128 * 1024 * 1024;
const READING_SCROLL_ID: &str = "docx_reading_area";

impl DocxViewerApp {
    pub(super) fn show_pages(&mut self, ui: &mut egui::Ui) -> Option<egui::Rect> {
        let available = egui::vec2(
            self.page_layout
                .page_width((ui.available_width() - 20.0).max(100.0)),
            ui.available_height().max(100.0),
        );
        let gap = ui.spacing().item_spacing.y + 8.0;
        let key = (available, gap);
        let (rows, layout_changed) = match self.page_rows.take() {
            Some((cached_key, rows)) if cached_key == key => (rows, false),
            _ => (self.build_page_rows(available, gap), true),
        };
        let search_match = self.scroll_to_match.take();
        let page_jump = self.scroll_to_page.take();
        let navigation_page = search_match.map(|found| found.page_index).or(page_jump);
        let restore_position = layout_changed && navigation_page.is_none();
        let horizontal_page = navigation_page.or(restore_position.then_some(self.current_page));
        let scroll_target = search_match
            .and_then(|found| {
                let top = rows.page_top(found.page_index)?;
                let page = rows.page(found.page_index)?;
                let y = found.bounds.map_or(top, |bounds| {
                    let center =
                        ((bounds.top + bounds.bottom) * 0.5 * page.scale).clamp(0.0, page.size.y);
                    (top + center - available.y * 0.5).max(0.0)
                });
                Some(y)
            })
            .or_else(|| page_jump.and_then(|page| rows.page_top(page)))
            .or_else(|| {
                if !restore_position {
                    return None;
                }
                let page = rows.page(self.current_page)?;
                Some(rows.page_top(self.current_page)? + page.size.y * self.reading_fraction.y)
            });

        let mut scroll_area = egui::ScrollArea::both()
            .id_salt(READING_SCROLL_ID)
            .animated(false)
            .auto_shrink([false, false]);
        if let Some(target) = scroll_target {
            let max_offset = (rows.total_height() - ui.available_height()).max(0.0);
            scroll_area = scroll_area.vertical_scroll_offset(target.min(max_offset));
        }
        let visible_pages = scroll_area.show_viewport(ui, |ui, viewport| {
            let content_width = rows.content_width(viewport.width());
            ui.set_min_size(egui::vec2(content_width, rows.total_height()));
            if let Some(page) = horizontal_page {
                if let Some(page_rect) = rows.page_rect(page, content_width) {
                    let delta = if restore_position && page_rect.width() > viewport.width() {
                        let max_offset = page_rect.width() - viewport.width();
                        let offset = (page_rect.width() * self.reading_fraction.x).min(max_offset);
                        viewport.left() - (page_rect.left() + offset)
                    } else {
                        let target = search_match
                            .and_then(|found| found.bounds)
                            .and_then(|bounds| {
                                search_bounds_to_rect(bounds, page_rect, rows.page(page)?.scale)
                            })
                            .unwrap_or(page_rect);
                        horizontal_reveal_delta(viewport, target)
                    };
                    if delta.abs() > f32::EPSILON {
                        ui.scroll_with_delta(egui::vec2(delta, 0.0));
                    }
                }
            }
            self.draw_visible_pages(ui, &rows, viewport, content_width)
        });
        // Keep the position egui actually landed on after applying and clamping scroll offsets.
        let viewport = egui::Rect::from_min_size(
            egui::Pos2::ZERO + visible_pages.state.offset,
            visible_pages.inner_rect.size(),
        );
        self.update_reading_position(ui.ctx(), &rows, viewport, scroll_target.is_some());

        let visible_match = self
            .visible_search_match(&rows, viewport)
            .map(|rect| rect.translate(visible_pages.inner_rect.min - viewport.min));
        self.page_rows = Some((key, rows));
        self.evict_distant_pages(&visible_pages.inner);
        visible_match
    }

    fn visible_search_match(&self, rows: &PageRows, viewport: egui::Rect) -> Option<egui::Rect> {
        let found = self.search_results.get(self.current_match_idx)?;
        let page = rows.page_rect(found.page_index, rows.content_width(viewport.width()))?;
        let scale = rows.page(found.page_index)?.scale;
        let rect = search_bounds_to_rect(found.bounds?, page, scale)?.intersect(viewport);
        rect.is_positive().then_some(rect)
    }

    fn build_page_rows(&self, available: egui::Vec2, gap: f32) -> PageRows {
        let pages = self
            .page_sizes
            .iter()
            .map(|(width, height)| {
                let scale = match self.zoom_mode {
                    ZoomMode::FitWidth => (available.x / width).clamp(MIN_ZOOM, MAX_ZOOM),
                    ZoomMode::FitPage => (available.x / width)
                        .min(available.y / height)
                        .clamp(MIN_ZOOM, MAX_ZOOM),
                    ZoomMode::Custom => self.zoom,
                };
                PageGeometry {
                    scale,
                    size: egui::vec2(width * scale, height * scale),
                }
            })
            .collect();
        self.page_layout.rows(pages, gap)
    }

    fn update_reading_position(
        &mut self,
        ctx: &egui::Context,
        rows: &PageRows,
        viewport: egui::Rect,
        programmatic_scroll: bool,
    ) {
        let previous_page = self.current_page;
        let previous_zoom = self.effective_zoom;
        let content_width = rows.content_width(viewport.width());
        if !programmatic_scroll && self.viewport_origin != viewport.min {
            let horizontal_only = self.viewport_origin.y == viewport.top();
            if let Some(page) = page_in_view(
                rows,
                viewport,
                content_width,
                self.current_page,
                horizontal_only,
            ) {
                self.current_page = page;
            }
        }
        self.viewport_origin = viewport.min;
        if let Some(page) = rows.page(self.current_page) {
            self.effective_zoom = page.scale;
        }
        if let Some(page) = rows.page_rect(self.current_page, content_width) {
            let offset = viewport.min - page.min;
            self.reading_fraction = egui::vec2(
                (offset.x / page.width()).clamp(0.0, 1.0),
                (offset.y / page.height()).clamp(0.0, 1.0),
            );
        }
        if previous_page != self.current_page || previous_zoom != self.effective_zoom {
            ctx.request_repaint();
        }
    }

    fn draw_visible_pages(
        &mut self,
        ui: &mut egui::Ui,
        rows: &PageRows,
        viewport: egui::Rect,
        content_width: f32,
    ) -> Vec<usize> {
        let mut visible = Vec::new();
        let origin = ui.max_rect().min.to_vec2();
        for page in rows
            .visible_rows(viewport, 0)
            .flat_map(|row| rows.pages_in_row(row))
        {
            let rect = rows
                .page_rect(page, content_width)
                .unwrap()
                .translate(origin);
            if !ui.is_rect_visible(rect) {
                continue;
            }
            visible.push(page);
            let scale = rows.page(page).unwrap().scale;
            if let Some(texture) = self.textures.get(&page) {
                paint_page(ui.painter(), rect, texture.texture.id());
                self.opening_trace.page_drawn();
            } else {
                document_viewer::paint_placeholder(
                    ui.painter(),
                    rect,
                    page,
                    ui.visuals().dark_mode,
                );
                if let Some(error) = self.failed_pages.get(&page) {
                    ui.painter().text(
                        rect.center_bottom() - egui::vec2(0.0, 8.0),
                        egui::Align2::CENTER_BOTTOM,
                        error,
                        egui::FontId::proportional(14.0),
                        egui::Color32::RED,
                    );
                } else {
                    self.start_page_request(page);
                }
            }
            self.paint_search_highlights(ui.painter(), page, rect, scale);
            let response = ui.interact(
                rect,
                ui.id().with(("docx_page_selection", page)),
                egui::Sense::click_and_drag(),
            );
            self.handle_page_selection(ui, &response, page, rect, scale);
        }
        visible
    }

    fn evict_distant_pages(&mut self, visible_pages: &[usize]) {
        let center = self.current_page;
        let mut evict = self
            .textures
            .keys()
            .copied()
            .filter(|page| {
                !visible_pages.contains(page) && page.abs_diff(center) > PAGE_CACHE_RADIUS
            })
            .collect::<Vec<_>>();
        evict.sort_by_key(|page| page.abs_diff(center));
        for page in evict {
            if let Some(texture) = self.textures.remove(&page) {
                self.cache_bytes = self.cache_bytes.saturating_sub(texture.bytes);
            }
        }

        if self.cache_bytes > PAGE_CACHE_BUDGET {
            let mut distant = self
                .textures
                .keys()
                .copied()
                .filter(|page| !visible_pages.contains(page))
                .collect::<Vec<_>>();
            distant.sort_by_key(|page| std::cmp::Reverse(page.abs_diff(center)));
            for page in distant {
                if self.cache_bytes <= PAGE_CACHE_BUDGET {
                    break;
                }
                if let Some(texture) = self.textures.remove(&page) {
                    self.cache_bytes = self.cache_bytes.saturating_sub(texture.bytes);
                }
            }
        }
    }
}

fn page_in_view(
    rows: &PageRows,
    viewport: egui::Rect,
    content_width: f32,
    current_page: usize,
    horizontal_only: bool,
) -> Option<usize> {
    let select_page = |row| {
        let mut visible = rows.pages_in_row(row).filter(|&page| {
            rows.page_rect(page, content_width)
                .is_some_and(|rect| rect.intersect(viewport).is_positive())
        });
        let first = visible.next()?;
        Some(if visible.any(|page| page == current_page) {
            current_page
        } else {
            first
        })
    };
    let mut visible_rows = rows.visible_rows(viewport, 0);
    if horizontal_only {
        let current_row = visible_rows
            .clone()
            .find(|&row| rows.pages_in_row(row).contains(&current_page));
        if let Some(page) = current_row.and_then(select_page) {
            return Some(page);
        }
    }
    visible_rows.find_map(select_page)
}

fn horizontal_reveal_delta(viewport: egui::Rect, target: egui::Rect) -> f32 {
    if target.width() > viewport.width() || target.left() < viewport.left() {
        viewport.left() - target.left()
    } else if target.right() > viewport.right() {
        viewport.right() - target.right()
    } else {
        0.0
    }
}

pub(super) fn paint_page(painter: &egui::Painter, rect: egui::Rect, texture: egui::TextureId) {
    painter.image(
        texture,
        rect,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
}

#[cfg(test)]
mod tests;
