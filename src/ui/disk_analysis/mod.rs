//! Disk usage analyzer full view (NTFS volumes, backed by the MTT Search
//! Service USN/MFT index): drive header with the scan state and rescan
//! action, a sidebar with drives, drive summary and the file-type donut, the
//! treemap toolbar, breadcrumb, treemap and category legend, the Largest /
//! Duplicates results panel and a status bar.
//!
//! Rendered by the standalone analyzer process (`crate::disk_analyzer`),
//! which runs as its own OS process (same model as the dedicated viewers)
//! so it gets an independent taskbar button and minimize/restore lifecycle.

mod deletion;
mod duplicates;
mod header;
mod largest_items;
mod legend;
mod results_panel;
mod sidebar;
mod sort_controls;
mod status_bar;
mod style;
pub(crate) mod toolbar;
pub(crate) mod treemap;
mod treemap_input;
mod treemap_interaction;
mod treemap_view;

pub(crate) use results_panel::{
    attach_row_menu, paint_cell, HEADER_ROW_H, ROW_HEIGHT, TABLE_FONT_SIZE,
};

use crate::app::disk_analysis_model::FileCategory;
use crate::app::disk_analysis_query::SizeMetric;
use crate::app::disk_analysis_state::DiskAnalysisState;
use crate::infrastructure::windows::formatting::format_size;
use crate::ui::components::settings_ui::SettingsIcon;
use eframe::egui;
use rust_i18n::t;

const SIDEBAR_MIN_W: f32 = 220.0;
const SIDEBAR_MAX_W: f32 = 270.0;

/// The analyzer viewport keeps the native Windows caption; mirror the app
/// theme onto it, including custom palette colors used by dedicated viewers.
#[cfg(target_os = "windows")]
fn sync_native_title_bar(state: &mut DiskAnalysisState, ctx: &egui::Context) {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, IsWindow};

    let cached = state.viewport_hwnd.map(|raw| HWND(raw as *mut _));
    let cached = match cached {
        Some(hwnd) if unsafe { IsWindow(Some(hwnd)) }.as_bool() => Some(hwnd),
        _ => {
            // Window was destroyed (or never found): force re-lookup.
            state.viewport_hwnd = None;
            state.viewport_title_bar_theme = None;
            None
        }
    };
    let hwnd = cached.or_else(|| {
        // Same title-lookup hack the main window uses (eframe exposes no
        // HWND for viewports). Retries each frame until the window exists.
        let title: Vec<u16> = format!("{}\0", t!("disk_analysis.title"))
            .encode_utf16()
            .collect();
        let found = unsafe { FindWindowW(None, PCWSTR(title.as_ptr())) }
            .ok()
            .filter(|h| !h.is_invalid());
        if let Some(h) = found {
            state.viewport_hwnd = Some(h.0 as isize);
        }
        state.viewport_title_bar_theme = None;
        found
    });
    if let Some(hwnd) = hwnd {
        let theme = (
            crate::ui::theme::current_mode(ctx),
            ctx.global_style().visuals.dark_mode,
        );
        if state.viewport_title_bar_theme != Some(theme) {
            crate::ui::theme::apply_native_title_bar(ctx, hwnd);
            state.viewport_title_bar_theme = Some(theme);
        }
    }
}

/// Category palette based on the Okabe-Ito colorblind-safe set: muted but
/// maximally separated in hue/lightness so slices stay distinguishable in
/// both themes (including after the light-mode darkening).
pub fn category_color(category: FileCategory, dark: bool) -> egui::Color32 {
    let (r, g, b) = match category {
        FileCategory::Video => (0, 114, 178),
        FileCategory::Images => (204, 121, 167),
        FileCategory::Audio => (230, 159, 0),
        FileCategory::Archives => (240, 228, 66),
        FileCategory::Code => (86, 180, 233),
        FileCategory::Documents => (0, 158, 110),
        FileCategory::System => (213, 94, 0),
        FileCategory::Other => (150, 150, 150),
    };
    if dark {
        egui::Color32::from_rgb(r, g, b)
    } else {
        // Slightly darker tones keep text readable on light backgrounds.
        egui::Color32::from_rgb(
            (r as f32 * 0.82) as u8,
            (g as f32 * 0.82) as u8,
            (b as f32 * 0.82) as u8,
        )
    }
}

fn mix(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let lerp = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    egui::Color32::from_rgba_unmultiplied(
        lerp(a.r(), b.r()),
        lerp(a.g(), b.g()),
        lerp(a.b(), b.b()),
        lerp(a.a(), b.a()),
    )
}

pub(crate) fn analyzer_text_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        ui.visuals().text_color()
    } else {
        ui.visuals().strong_text_color()
    }
}

pub(crate) fn panel_secondary_text_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        ui.visuals().weak_text_color()
    } else {
        analyzer_text_color(ui)
    }
}

/// Render one analyzer frame into `ui`. The standalone process wraps this
/// in its root panel; close/Escape are handled by that process.
pub fn render_analyzer_body(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();

    #[cfg(target_os = "windows")]
    sync_native_title_bar(state, &ctx);

    if state.poll() {
        ctx.request_repaint();
    }
    // Schedule filter/top-K/search jobs whose inputs changed (debounced).
    state.sync_query_jobs();

    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(crate::ui::theme::effects::base(
            &ctx,
            ui.visuals().panel_fill,
        )))
        .show(ui, |ui| {
            if !ui.visuals().dark_mode {
                let color = analyzer_text_color(ui);
                ui.visuals_mut().override_text_color = Some(color);
            }
            header::render(state, ui);
            status_bar::render(state, ui);
            // Added after the status bar so the results panel sits above it.
            results_panel::render_results_panel(state, ui);
            render_sidebar_panel(state, ui);

            egui::CentralPanel::default()
                .frame(
                    egui::Frame::NONE
                        .fill(crate::ui::theme::effects::content(
                            &ctx,
                            ui.visuals().panel_fill,
                        ))
                        .inner_margin(egui::Margin {
                            left: 14,
                            right: 14,
                            top: 12,
                            bottom: 10,
                        }),
                )
                .show(ui, |ui| {
                    let search_results_rect = toolbar::render_toolbar(state, ui);
                    render_breadcrumb(state, ui);
                    ui.add_space(6.0);
                    // The legend belongs to the treemap: directly below it.
                    egui::Panel::bottom(egui::Id::new("disk_analysis_legend"))
                        .show_separator_line(false)
                        .resizable(false)
                        .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                            top: 8,
                            ..Default::default()
                        }))
                        .show(ui, |ui| legend::render(state, ui));
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ui, |ui| {
                            treemap_view::render(state, ui, search_results_rect)
                        });
                });
        });
    // Toolbar edits happen inside the panel above, so deadlines must be read
    // after rendering. Poll only while a worker is actually outstanding.
    if let Some(delay) = state.query_repaint_after() {
        ctx.request_repaint_after(delay);
    }
    if state.has_background_work() {
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
    }
    deletion::render(state, &ctx);
}

/// Sidebar width follows the window, within bounds that keep the drive
/// rows legible without taking area from the treemap.
fn render_sidebar_panel(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    let width = (ui.available_width() * 0.2).clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W);
    let panel = egui::Panel::left(egui::Id::new("disk_analysis_sidebar"))
        .resizable(false)
        .show_separator_line(false)
        .exact_size(width)
        .frame(
            egui::Frame::NONE
                .fill(crate::ui::theme::effects::bar(
                    ui.ctx(),
                    ui.visuals().panel_fill,
                ))
                .inner_margin(egui::Margin {
                    left: 12,
                    right: 12,
                    top: 12,
                    bottom: 8,
                }),
        )
        .show(ui, |ui| {
            // Leave a gap beside the scrollbar even when it expands on hover.
            let scroll = &mut ui.spacing_mut().scroll;
            scroll.floating_allocated_width = scroll.bar_width + 8.0;
            egui::ScrollArea::vertical()
                .id_salt("disk_analysis_sidebar_scroll")
                .show(ui, |ui| sidebar::render_sidebar(state, ui));
        });
    let rect = panel.response.rect;
    ui.painter().vline(
        rect.right() - 0.5,
        rect.y_range(),
        egui::Stroke::new(1.0, style::colors(ui.ctx()).separator),
    );
}

pub fn category_label(category: FileCategory) -> String {
    let key = match category {
        FileCategory::Video => "disk_analysis.category_video",
        FileCategory::Images => "disk_analysis.category_images",
        FileCategory::Audio => "disk_analysis.category_audio",
        FileCategory::Archives => "disk_analysis.category_archives",
        FileCategory::Code => "disk_analysis.category_code",
        FileCategory::Documents => "disk_analysis.category_documents",
        FileCategory::System => "disk_analysis.category_system",
        FileCategory::Other => "disk_analysis.category_other",
    };
    t!(key).to_string()
}

fn render_breadcrumb(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    let Some(model) = state.model.clone() else {
        return;
    };
    let stack = state.drill_stack.clone();
    // Segment target encodes the stack position so a click truncates the
    // drill trail exactly like the main app's address bar navigation.
    let segments: Vec<(String, String)> = stack
        .iter()
        .enumerate()
        .map(|(i, &idx)| (model.nodes[idx as usize].name.clone(), i.to_string()))
        .collect();
    let colors = style::colors(ui.ctx());
    let clicked = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            style::inline_icon(ui, SettingsIcon::Folder, style::ICON_SIZE, colors.secondary);
            crate::ui::components::breadcrumb::render_breadcrumb_trail(ui, &segments)
        })
        .inner;
    if let Some(target) = clicked {
        if let Ok(pos) = target.parse::<usize>() {
            if pos + 1 < stack.len() {
                state.drill_stack.truncate(pos + 1);
                state.hovered = None;
                ui.ctx().request_repaint();
            }
        }
    }
}

pub(crate) fn format_metric_value(metric: SizeMetric, value: u64) -> String {
    match metric {
        SizeMetric::FileCount => value.to_string(),
        SizeMetric::Allocated | SizeMetric::Logical => format_size(value),
    }
}
