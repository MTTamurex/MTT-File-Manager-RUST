use std::collections::HashSet;
use std::num::NonZeroUsize;
use std::ops::Range;

use eframe::egui;
use lru::LruCache;

use super::rendering::paint_page;
use super::DocxViewerApp;
use crate::document_viewer::virtual_layout::VariableRows;
use crate::document_viewer::{self, slot_height, Thumbnail, SLOT_GAP, THUMB_MAX_H, THUMB_MAX_W};

pub(super) struct Sidebar {
    pub(super) visible: bool,
    pub(super) keyboard_focus: bool,
    rows: Option<VariableRows>,
    last_centered_page: Option<usize>,
    textures: LruCache<usize, egui::TextureHandle>,
    pending: bool,
    failed: HashSet<usize>,
}

impl Default for Sidebar {
    fn default() -> Self {
        Self {
            visible: true,
            keyboard_focus: false,
            rows: None,
            last_centered_page: None,
            textures: LruCache::new(NonZeroUsize::new(96).unwrap()),
            pending: false,
            failed: HashSet::new(),
        }
    }
}

impl Sidebar {
    pub(super) fn has_pending_thumbnail(&self) -> bool {
        self.pending
    }

    pub(super) fn complete_thumbnail(&mut self, page: usize, texture: Option<egui::TextureHandle>) {
        self.pending = false;
        if let Some(texture) = texture {
            self.textures.put(page, texture);
        } else {
            self.failed.insert(page);
        }
    }
}

impl DocxViewerApp {
    pub(super) fn show_sidebar(&mut self, root_ui: &mut egui::Ui) -> Range<usize> {
        if !self.sidebar.visible {
            self.sidebar.keyboard_focus = false;
            self.sidebar.last_centered_page = None;
            return 0..0;
        }
        let mut visible = 0..0;
        let panel = document_viewer::sidebar(root_ui, "docx_thumbnail_sidebar", |ui, hide| {
            if hide {
                self.sidebar.visible = false;
            }
            let rows = self.sidebar.rows.take().unwrap_or_else(|| {
                VariableRows::new(
                    self.page_sizes
                        .iter()
                        .map(|&size| slot_height(thumbnail_size(size).y)),
                    SLOT_GAP,
                )
            });
            let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
            let manually_scrolling = ui.rect_contains_pointer(ui.max_rect())
                && ui.input(|input| {
                    input.smooth_scroll_delta().y.abs() > f32::EPSILON
                        || input.pointer.primary_down()
                });
            if manually_scrolling {
                self.sidebar.keyboard_focus = true;
                self.sidebar.last_centered_page = Some(self.current_page);
            } else if self.sidebar.last_centered_page != Some(self.current_page) {
                let height = ui.available_height();
                if let Some(offset) = rows.centered_scroll_offset(self.current_page, height) {
                    scroll = scroll.vertical_scroll_offset(
                        offset.min((rows.total_height() - height).max(0.0)),
                    );
                    self.sidebar.last_centered_page = Some(self.current_page);
                }
            }

            scroll.show_viewport(ui, |ui, viewport| {
                ui.set_min_size(egui::vec2(viewport.width(), rows.total_height()));
                let origin = ui.max_rect().min;
                visible = rows.visible_range(viewport, 0);
                for page in visible.clone() {
                    let rect = egui::Rect::from_min_size(
                        origin + egui::vec2(0.0, rows.top(page).unwrap()),
                        egui::vec2(viewport.width(), rows.height(page).unwrap()),
                    );
                    let response = ui.interact(
                        rect,
                        ui.id().with(("docx_thumbnail", page)),
                        egui::Sense::click(),
                    );
                    let thumbnail = if let Some(texture) = self.sidebar.textures.get(&page) {
                        Thumbnail::Image(texture.id())
                    } else if self.sidebar.failed.contains(&page) {
                        Thumbnail::Unavailable
                    } else {
                        Thumbnail::Loading
                    };
                    if response.clicked() {
                        self.sidebar.keyboard_focus = true;
                        self.set_page(page);
                        ui.ctx().request_repaint();
                    }
                    document_viewer::paint_thumbnail(
                        ui,
                        &response,
                        page,
                        self.current_page == page,
                        thumbnail_size(self.page_sizes[page]),
                        thumbnail,
                        paint_page,
                    );
                }
            });
            self.sidebar.rows = Some(rows);
        });
        if root_ui.input(|input| input.pointer.any_pressed()) {
            self.sidebar.keyboard_focus = panel.contains_pointer();
        }
        visible
    }

    pub(super) fn request_visible_thumbnail(&mut self, mut visible: Range<usize>) {
        if !self.sidebar.visible || self.sidebar.pending {
            return;
        }
        if let Some(page) = visible.find(|page| {
            !self.sidebar.textures.contains(page) && !self.sidebar.failed.contains(page)
        }) {
            self.sidebar.pending = self
                .worker
                .as_ref()
                .is_some_and(|worker| worker.request_thumbnail(page));
        }
    }
}

fn thumbnail_size((width, height): (f32, f32)) -> egui::Vec2 {
    let scale = (THUMB_MAX_W / width).min(THUMB_MAX_H / height);
    egui::vec2((width * scale).max(1.0), (height * scale).max(1.0))
}
