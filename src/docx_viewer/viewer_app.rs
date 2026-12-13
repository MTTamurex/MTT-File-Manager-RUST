use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;
use rust_i18n::t;

use super::render_worker::DocxRenderWorker;
use super::search::SearchMatch;
use crate::document_viewer::virtual_layout::{PageLayout, PageRows};
use crate::document_viewer::PageInput;
use crate::infrastructure::diagnostic_logger::docx_trace::FirstPageTrace;

mod rendering;
mod search;
mod search_panel;
mod selection;
mod sidebar;
mod status_bar;
mod toolbar;
mod worker_events;

use selection::{DragSelection, TextSelection};
use sidebar::Sidebar;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ZoomMode {
    FitWidth,
    FitPage,
    Custom,
}

enum ViewerStatus {
    Opening,
    Ready,
    Failed(String),
}

pub(super) struct PageTexture {
    texture: egui::TextureHandle,
    bytes: usize,
}

pub(super) struct DocxViewerApp {
    file_path: PathBuf,
    worker: Option<DocxRenderWorker>,
    opening_trace: FirstPageTrace,
    status: ViewerStatus,
    page_sizes: Vec<(f32, f32)>,
    textures: HashMap<usize, PageTexture>,
    pending: HashSet<usize>,
    failed_pages: HashMap<usize, String>,
    cache_bytes: usize,
    current_page: usize,
    page_input: PageInput,
    page_layout: PageLayout,
    page_rows: Option<((egui::Vec2, f32), PageRows)>,
    viewport_origin: egui::Pos2,
    reading_fraction: egui::Vec2,
    scroll_to_page: Option<usize>,
    scroll_to_match: Option<SearchMatch>,
    sidebar: Sidebar,
    search_active: bool,
    search_query: String,
    search_input_focus_requested: bool,
    search_input_has_focus: bool,
    search_results: Vec<SearchMatch>,
    current_match_idx: usize,
    search_generation: u64,
    search_in_progress: bool,
    last_searched_query: String,
    zoom_mode: ZoomMode,
    zoom: f32,
    effective_zoom: f32,
    dark_mode: Option<bool>,
    native_hwnd: Option<isize>,
    last_theme_poll: Instant,
    last_memory_activity: Instant,
    last_memory_trim_check: Instant,
    last_memory_trim_request: Instant,
    memory_trim_was_pending: bool,
    memory_activity_generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
    skipped_images: usize,
    drag_selection: Option<DragSelection>,
    selection: Option<TextSelection>,
    selection_generation: u64,
    copy_feedback_until: Option<Instant>,
}

impl DocxViewerApp {
    pub fn new(path: PathBuf, dark_mode: bool) -> Self {
        let now = Instant::now();
        Self {
            file_path: path,
            worker: None,
            opening_trace: FirstPageTrace::new(),
            status: ViewerStatus::Opening,
            page_sizes: Vec::new(),
            textures: HashMap::new(),
            pending: HashSet::new(),
            failed_pages: HashMap::new(),
            cache_bytes: 0,
            current_page: 0,
            page_input: PageInput::default(),
            page_layout: PageLayout::OnePage,
            page_rows: None,
            viewport_origin: egui::Pos2::ZERO,
            reading_fraction: egui::Vec2::ZERO,
            scroll_to_page: None,
            scroll_to_match: None,
            sidebar: Sidebar::default(),
            search_active: false,
            search_query: String::new(),
            search_input_focus_requested: false,
            search_input_has_focus: false,
            search_results: Vec::new(),
            current_match_idx: 0,
            search_generation: 0,
            search_in_progress: false,
            last_searched_query: String::new(),
            zoom_mode: ZoomMode::FitWidth,
            zoom: 1.0,
            effective_zoom: 1.0,
            dark_mode: Some(dark_mode),
            native_hwnd: None,
            last_theme_poll: now,
            last_memory_activity: now,
            last_memory_trim_check: now,
            last_memory_trim_request: now.checked_sub(Duration::from_secs(10)).unwrap_or(now),
            memory_trim_was_pending: true,
            memory_activity_generation: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            skipped_images: 0,
            drag_selection: None,
            selection: None,
            selection_generation: 0,
            copy_feedback_until: None,
        }
    }

    fn ensure_worker(&mut self, ctx: &egui::Context) {
        if self.worker.is_none() && matches!(self.status, ViewerStatus::Opening) {
            self.worker = Some(DocxRenderWorker::spawn(
                self.file_path.clone(),
                ctx.clone(),
                self.opening_trace.trace(),
            ));
        }
    }

    fn start_page_request(&mut self, page_index: usize) {
        if self.textures.contains_key(&page_index)
            || self.pending.contains(&page_index)
            || self.failed_pages.contains_key(&page_index)
        {
            return;
        }
        if self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.request_page(page_index))
        {
            self.pending.insert(page_index);
        }
    }

    fn poll_theme(&mut self, ctx: &egui::Context) {
        if let Some(mode) =
            crate::viewer_runtime::poll_saved_theme_change(ctx, &mut self.last_theme_poll)
        {
            crate::ui::theme::apply_viewer_visuals(ctx, mode);
            if let Some(raw) = self.native_hwnd {
                crate::ui::theme::apply_native_title_bar(
                    ctx,
                    windows::Win32::Foundation::HWND(raw as *mut _),
                );
            }
        }
        crate::viewer_runtime::schedule_saved_theme_poll(ctx, self.last_theme_poll);
    }

    fn memory_trim_has_pending_work(&self) -> bool {
        matches!(self.status, ViewerStatus::Opening)
            || self.search_in_progress
            || !self.pending.is_empty()
            || self.sidebar.has_pending_thumbnail()
            || self
                .worker
                .as_ref()
                .is_some_and(DocxRenderWorker::has_pending_results)
    }

    fn run_idle_working_set_trim(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        if ctx.input(|input| !input.raw.events.is_empty()) {
            self.last_memory_activity = now;
            self.memory_activity_generation
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        }

        let has_pending_work = self.memory_trim_has_pending_work();
        if has_pending_work {
            if !self.memory_trim_was_pending {
                self.memory_activity_generation
                    .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                self.last_memory_activity = now;
            }
            self.memory_trim_was_pending = true;
            ctx.request_repaint_after(Duration::from_secs(1));
        } else if self.memory_trim_was_pending {
            self.memory_trim_was_pending = false;
            self.last_memory_activity = now;
        }

        let trim_check_interval = crate::image_viewer::metrics::working_set_trim_check_interval();
        let since_last_check = now.duration_since(self.last_memory_trim_check);
        if since_last_check < trim_check_interval {
            if !has_pending_work {
                ctx.request_repaint_after(trim_check_interval - since_last_check);
            }
            return;
        }
        self.last_memory_trim_check = now;

        let working_set_bytes = crate::image_viewer::metrics::current_working_set_bytes();
        if !crate::image_viewer::metrics::idle_trim_is_due(
            now,
            self.last_memory_activity,
            self.last_memory_trim_request,
            working_set_bytes,
            has_pending_work,
        ) {
            if !has_pending_work
                && working_set_bytes >= crate::image_viewer::metrics::working_set_trim_min_bytes()
            {
                let wait = crate::image_viewer::metrics::idle_trim_wait_remaining(
                    now,
                    self.last_memory_activity,
                    self.last_memory_trim_request,
                );
                ctx.request_repaint_after(wait.max(trim_check_interval));
            }
            return;
        }

        let generation = self
            .memory_activity_generation
            .load(std::sync::atomic::Ordering::Acquire);
        let cache_trim_requested = self
            .worker
            .as_ref()
            .is_some_and(DocxRenderWorker::request_cache_trim);
        let working_set_trim_requested =
            crate::image_viewer::metrics::request_idle_working_set_trim(
                std::sync::Arc::clone(&self.memory_activity_generation),
                generation,
            );
        if cache_trim_requested || working_set_trim_requested {
            self.last_memory_trim_request = now;
            let wait = crate::image_viewer::metrics::idle_trim_wait_remaining(
                now,
                self.last_memory_activity,
                now,
            );
            ctx.request_repaint_after(wait.max(trim_check_interval));
        }
    }
}

impl eframe::App for DocxViewerApp {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        crate::viewer_runtime::poll_viewer_fonts(ctx);
        if self.dark_mode.take().is_some() {
            crate::ui::theme::apply_viewer_visuals(ctx, crate::viewer_runtime::saved_theme_mode());
            use raw_window_handle::HasWindowHandle;
            if let Ok(handle) = frame.window_handle() {
                if let raw_window_handle::RawWindowHandle::Win32(wh) = handle.as_raw() {
                    let hwnd = windows::Win32::Foundation::HWND(wh.hwnd.get() as _);
                    self.native_hwnd = Some(wh.hwnd.get());
                    crate::infrastructure::windows::center_window_on_primary_monitor(hwnd);
                    crate::ui::theme::apply_native_title_bar(ctx, hwnd);
                }
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        self.ensure_worker(ctx);
        self.poll_worker(ctx);
        self.run_idle_working_set_trim(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_theme(&ctx);
        ui.set_style(ctx.global_style());

        match &self.status {
            ViewerStatus::Opening => {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.centered_and_justified(|ui| {
                        ui.spinner();
                        ui.label(t!("docxviewer.loading_document").to_string());
                    });
                });
                return;
            }
            ViewerStatus::Failed(error) => {
                let error = error.clone();
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            egui::RichText::new(error)
                                .color(egui::Color32::RED)
                                .size(16.0),
                        );
                    });
                });
                return;
            }
            ViewerStatus::Ready => {}
        }

        self.handle_search_shortcuts(&ctx);
        self.handle_selection_shortcuts(&ctx);
        self.handle_keyboard(&ctx);
        self.show_toolbar(ui);
        self.show_status_bar(ui);
        let thumbnails = self.show_sidebar(ui);
        let reading_area = egui::CentralPanel::default().show(ui, |ui| self.show_pages(ui));
        self.show_search_panel(&ctx, reading_area.response.rect, reading_area.inner);
        self.request_visible_thumbnail(thumbnails);
    }
}

pub(super) struct ErrorApp {
    pub message: String,
}

impl eframe::App for ErrorApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        crate::viewer_runtime::poll_viewer_fonts(ctx);
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.centered_and_justified(|ui| {
                ui.label(
                    egui::RichText::new(&self.message)
                        .color(egui::Color32::RED)
                        .size(16.0),
                );
            });
        });
    }
}
