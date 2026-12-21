//! Bottom results panel of the disk analyzer: resizable, collapsible and
//! tabbed (Largest / Duplicates — plan section 8).
//!
//! Tables are projections over `Vec<u32>` node indices; names/paths are
//! materialized only for rows actually painted this frame.

use super::{duplicates, largest_items, style};
use crate::app::disk_analysis_state::{DiskAnalysisState, ResultsTab};
use crate::ui::components::settings_ui::{self, paint_icon, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

const MIN_PANEL_H: f32 = 96.0;
const MAX_PANEL_H: f32 = 800.0;
/// Most of the window height the expanded panel may cover, so the treemap
/// keeps its room in short windows (the saved height is left unchanged).
const MAX_PANEL_SHARE: f32 = 0.55;
const RESIZE_HANDLE_H: f32 = 7.0;
const GRIP_W: f32 = 36.0;
const GRIP_H: f32 = 3.0;
/// Tab strip + collapse chrome height while collapsed.
pub const PANEL_CHROME_H: f32 = 42.0;
/// Default row height of every virtualized table here.
pub const ROW_HEIGHT: f32 = 28.0;
/// Header row height of sortable tables.
pub const HEADER_ROW_H: f32 = 30.0;
pub const TABLE_FONT_SIZE: f32 = 14.0;

fn increase_results_font(ui: &mut egui::Ui) {
    for style in [
        egui::TextStyle::Body,
        egui::TextStyle::Button,
        egui::TextStyle::Monospace,
        egui::TextStyle::Small,
    ] {
        if let Some(font) = ui.style_mut().text_styles.get_mut(&style) {
            font.size += 1.0;
        }
    }
}

fn panel_id(collapsed: bool) -> egui::Id {
    egui::Id::new(if collapsed {
        "disk_analysis_results_collapsed"
    } else {
        "disk_analysis_results_expanded"
    })
}

pub fn render_results_panel(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    let collapsed = state.results_collapsed;
    // Keep collapsed and expanded geometry in separate egui states. Reusing
    // one ID makes the collapsed chrome size replace the user's resized height.
    let panel_height = if collapsed {
        PANEL_CHROME_H
    } else {
        expanded_height(state.results_height, ui.available_height())
    };
    let panel = egui::Panel::bottom(panel_id(collapsed))
        .show_separator_line(false)
        .resizable(false)
        .exact_size(panel_height)
        .frame(
            egui::Frame::NONE
                .fill(crate::ui::theme::effects::content(
                    ui.ctx(),
                    ui.visuals().panel_fill,
                ))
                .inner_margin(egui::Margin::ZERO),
        );

    panel.show(ui, |ui| {
        let item_spacing_y = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 0.0;
        if !collapsed {
            render_resize_handle(state, ui, panel_height);
        }
        render_panel_chrome(state, ui);
        if state.results_collapsed || state.results_tab != ResultsTab::Duplicates {
            state.duplicates.review.close();
        }
        if !collapsed {
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    increase_results_font(ui);
                    ui.spacing_mut().item_spacing.y = item_spacing_y;
                    match state.results_tab {
                        ResultsTab::Largest => largest_items::render(state, ui),
                        ResultsTab::Duplicates => duplicates::render(state, ui),
                    }
                });
        }
    });
}

fn expanded_height(saved: f32, available: f32) -> f32 {
    let max = (available * MAX_PANEL_SHARE).clamp(MIN_PANEL_H, MAX_PANEL_H);
    saved.clamp(MIN_PANEL_H, max)
}

/// `shown` is the height on screen, which may be below the saved one.
fn render_resize_handle(state: &mut DiskAnalysisState, ui: &mut egui::Ui, shown: f32) {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), RESIZE_HANDLE_H),
        egui::Sense::drag(),
    );
    let active = response.hovered() || response.dragged();
    if active {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    if response.dragged() {
        let delta = ui.input(|input| input.pointer.delta().y);
        state.results_height = (shown - delta).clamp(MIN_PANEL_H, MAX_PANEL_H);
        ui.ctx().request_repaint();
    }
    let colors = style::colors(ui.ctx());
    ui.painter().hline(
        rect.x_range(),
        rect.top() + 0.5,
        egui::Stroke::new(1.0, colors.separator),
    );
    // Small grip in the middle of the divider; accent while in use.
    let grip = egui::Rect::from_center_size(
        egui::pos2(rect.center().x, rect.top() + 0.5),
        egui::vec2(GRIP_W, GRIP_H),
    );
    let grip_color = if active {
        colors.accent
    } else {
        colors.card_border
    };
    ui.painter().rect_filled(grip, GRIP_H / 2.0, grip_color);
}

fn render_panel_chrome(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), PANEL_CHROME_H),
        egui::Sense::hover(),
    );
    let colors = style::colors(ui.ctx());
    let (fill, _) = crate::ui::theme::viewer_bar_colors(ui.ctx());
    ui.painter().rect_filled(rect, 0.0, fill);
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        egui::Stroke::new(1.0, colors.separator),
    );

    let content_rect = rect.shrink2(egui::vec2(14.0, 0.0));
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(content_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (tab, icon, label) in [
                (
                    ResultsTab::Largest,
                    SettingsIcon::ListOrdered,
                    t!("disk_analysis.tab_largest"),
                ),
                (
                    ResultsTab::Duplicates,
                    SettingsIcon::Copy,
                    t!("disk_analysis.tab_duplicates"),
                ),
            ] {
                if tab_button(ui, icon, &label, state.results_tab == tab).clicked() {
                    state.results_tab = tab;
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let hint = if state.results_collapsed {
                    t!("disk_analysis.panel_expand")
                } else {
                    t!("disk_analysis.panel_collapse")
                };
                let (rect, response) =
                    ui.allocate_exact_size(egui::Vec2::splat(28.0), egui::Sense::click());
                let response = response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(hint.to_string());
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        ui.is_enabled(),
                        hint.as_ref(),
                    )
                });
                if response.hovered() {
                    ui.painter()
                        .rect_filled(rect, style::CONTROL_RADIUS, colors.control_hover);
                }
                if response.has_focus() {
                    settings_ui::paint_focus_outline(ui, rect, style::CONTROL_RADIUS);
                }
                crate::ui::disclosure::paint(
                    ui.painter(),
                    rect.center(),
                    !state.results_collapsed,
                    crate::ui::disclosure::SECTION_SIZE,
                    colors.secondary,
                );
                if response.clicked() {
                    state.results_collapsed = !state.results_collapsed;
                }
            });
        },
    );
}

/// Tab of the results panel: icon and label, accent underline when active.
fn tab_button(ui: &mut egui::Ui, icon: SettingsIcon, label: &str, active: bool) -> egui::Response {
    const PAD_X: f32 = 14.0;
    const GAP: f32 = 7.0;
    let colors = style::colors(ui.ctx());
    let font = egui::FontId::proportional(style::BODY_SIZE + 0.5);
    let text_color = if active {
        colors.text
    } else {
        colors.secondary
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, text_color);
    let width = PAD_X * 2.0 + style::ICON_SIZE + GAP + galley.size().x;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, PANEL_CHROME_H), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, active, label));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if active {
            painter.rect_filled(rect, 0.0, settings_ui::accent_tint(ui.ctx()));
            painter.hline(
                rect.x_range(),
                rect.bottom() - 1.0,
                egui::Stroke::new(2.0, colors.accent),
            );
        } else if response.hovered() {
            painter.rect_filled(rect, 0.0, colors.control_hover);
        }
        let icon_color = if active {
            colors.accent
        } else {
            colors.secondary
        };
        let icon_center = egui::pos2(
            rect.left() + PAD_X + style::ICON_SIZE / 2.0,
            rect.center().y,
        );
        paint_icon(painter, icon, icon_center, style::ICON_SIZE, icon_color);
        let pos = egui::pos2(
            icon_center.x + style::ICON_SIZE / 2.0 + GAP,
            rect.center().y - galley.size().y / 2.0,
        );
        painter.galley(pos, galley, text_color);
        if response.has_focus() {
            settings_ui::paint_focus_outline(ui, rect.shrink(2.0), style::CONTROL_RADIUS);
        }
    }
    response
}

// ---------------------------------------------------------------------------
// Cell painting for result tables.
// ---------------------------------------------------------------------------

/// Paints one truncated table cell starting at `*x` with the given slot
/// width; advances `*x` and returns whether text was truncated. Uses the
/// actual font metrics rather than estimating width from character counts.
pub(crate) fn paint_cell(
    painter: &egui::Painter,
    row_rect: egui::Rect,
    x: &mut f32,
    width: f32,
    text: &str,
    align_right: bool,
    color: egui::Color32,
) -> bool {
    const PAD: f32 = 6.0;
    let max_w = width - PAD * 2.0;
    if max_w <= 4.0 || text.is_empty() {
        *x += width;
        return !text.is_empty();
    }
    let font_id = egui::FontId::proportional(TABLE_FONT_SIZE);
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font_id, color, max_w);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = painter.layout_job(job);
    let truncated = galley.elided;
    let pos = if align_right {
        egui::pos2(
            *x + width - PAD - galley.size().x,
            row_rect.center().y - galley.size().y / 2.0,
        )
    } else {
        egui::pos2(*x + PAD, row_rect.center().y - galley.size().y / 2.0)
    };
    let cell = egui::Rect::from_min_size(
        egui::pos2(*x, row_rect.top()),
        egui::vec2(width, row_rect.height()),
    );
    painter
        .with_clip_rect(painter.clip_rect().intersect(cell))
        .galley(pos, galley, color);
    *x += width;
    truncated
}

/// Context menu shared by result rows: **Open in main app** everywhere, plus
/// **Copy path** on the Duplicates report (plan sections 4 and 7).
pub(crate) fn attach_row_menu(
    state: &mut DiskAnalysisState,
    ui: &mut egui::Ui,
    resp: &egui::Response,
    idx: u32,
    include_copy_path: bool,
) -> bool {
    use egui::SetOpenCommand;
    // The restricted-items node has no path: nothing to open or copy.
    if state
        .model
        .as_ref()
        .is_some_and(|model| model.is_synthetic(idx))
    {
        return false;
    }
    let menu_id = egui::Id::new("disk_analysis_row_menu").with(idx);
    let open_cmd = if resp.secondary_clicked() {
        Some(SetOpenCommand::Bool(true))
    } else if resp.clicked() {
        Some(SetOpenCommand::Bool(false))
    } else {
        None
    };
    let mut activated = false;
    let menu = egui::Popup::context_menu(resp)
        .id(menu_id)
        .open_memory(open_cmd);
    if let Some(menu_resp) = menu.show(|ui| {
        let open = ui
            .button(t!("disk_analysis.open_in_main_app").to_string())
            .clicked();
        let copy = if include_copy_path {
            ui.button(t!("disk_analysis.copy_path").to_string())
                .clicked()
        } else {
            false
        };
        (open, copy)
    }) {
        let (open_clicked, copy_clicked) = menu_resp.inner;
        if open_clicked || copy_clicked {
            if let Some(model) = state.model.clone() {
                let target = model.path_of(idx);
                let is_dir = model.nodes[idx as usize].is_dir;
                if open_clicked {
                    crate::disk_analyzer::open_in_main::open_path_in_main_app(&target, is_dir);
                } else {
                    let _ = crate::application::file_operations::copy_path_to_clipboard(
                        std::path::Path::new(&target),
                    );
                }
            }
            egui::Popup::close_id(ui.ctx(), menu_id);
            activated = true;
        }
    }
    activated
}

#[cfg(test)]
mod tests {
    use super::panel_id;

    #[test]
    fn expanded_panel_leaves_room_for_the_treemap_in_short_windows() {
        use super::{expanded_height, MAX_PANEL_H, MIN_PANEL_H};
        assert_eq!(expanded_height(300.0, 1000.0), 300.0);
        assert_eq!(expanded_height(700.0, 600.0), 330.0);
        assert_eq!(expanded_height(10.0, 1000.0), MIN_PANEL_H);
        assert_eq!(expanded_height(2000.0, 4000.0), MAX_PANEL_H);
        assert_eq!(expanded_height(500.0, 100.0), MIN_PANEL_H);
    }

    #[test]
    fn collapsed_panel_does_not_overwrite_expanded_geometry() {
        assert_ne!(panel_id(false), panel_id(true));
        assert_eq!(panel_id(false), panel_id(false));
    }

    #[test]
    fn larger_result_fonts_are_local_to_the_result_content() {
        let ctx = eframe::egui::Context::default();
        let _ = ctx.run_ui(eframe::egui::RawInput::default(), |ui| {
            let before = ui.style().text_styles.clone();
            ui.scope(|ui| {
                super::increase_results_font(ui);
                assert_eq!(
                    ui.style().text_styles[&eframe::egui::TextStyle::Body].size,
                    before[&eframe::egui::TextStyle::Body].size + 1.0
                );
            });
            assert_eq!(ui.style().text_styles, before);
        });
        const { assert!(super::TABLE_FONT_SIZE > 12.5) };
        const { assert!(super::ROW_HEIGHT >= super::TABLE_FONT_SIZE + 8.0) };
    }
}
