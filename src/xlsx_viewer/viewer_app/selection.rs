use std::time::{Duration, Instant};

use betteroffice_xlsx::{CellRange, CellRef, MAX_COLS, MAX_ROWS};
use clipboard_win::{formats, Setter};
use eframe::egui;
use rust_i18n::t;

use super::{RenderKey, XlsxViewerApp};
use crate::infrastructure::windows_clipboard::{clipboard_sequence_number, open};

mod ranges;
pub(super) use ranges::SheetSelection;

#[cfg(test)]
mod interaction_tests;

const COPY_FEEDBACK: Duration = Duration::from_millis(900);

pub(super) const GREEN: egui::Color32 = egui::Color32::from_rgb(16, 142, 84);

impl XlsxViewerApp {
    pub(super) fn clear_selection(&mut self) {
        self.selection = SheetSelection::default();
        self.selection_changed();
    }

    fn selection_changed(&mut self) {
        self.selection_generation = self.selection_generation.wrapping_add(1);
        self.copy_sequence = None;
        self.copy_feedback_until = None;
        self.copy_error = None;
    }

    pub(super) fn select_target(&mut self, ctx: &egui::Context, target: CellRange) {
        ctx.memory_mut(|memory| memory.stop_text_input());
        self.search_input_has_focus = false;
        self.selection_changed();
        self.selection.dragging = false;
        self.selection
            .select(target, ctx.input(|input| input.modifiers), &self.merges);
        ctx.request_repaint();
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn handle_sheet_selection(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        key: RenderKey,
        clip_origin: egui::Pos2,
        pixels_per_point: f32,
        frozen_width: f32,
        frozen_height: f32,
    ) {
        let Some(texture) = &self.texture else { return };
        let grid = &texture.geometry;
        let scale = key.zoom / pixels_per_point.max(0.5);
        let area = egui::Rect::from_min_size(
            clip_origin,
            egui::vec2(key.viewport.width, key.viewport.height) * scale,
        )
        .intersect(ui.clip_rect());
        let cell_at = |pos: egui::Pos2| {
            if !area.is_positive() || !area.contains(pos) {
                return None;
            }
            let (x, y) = point_in_sheet(
                pos.min(egui::pos2(
                    area.right().next_down(),
                    area.bottom().next_down(),
                )),
                area,
                key,
                key.zoom,
                pixels_per_point,
                frozen_width,
                frozen_height,
            )?;
            let cell = CellRef::new(
                grid.row_at_y(y).min(MAX_ROWS - 1),
                grid.col_at_x(x).min(MAX_COLS - 1),
            );
            Some(
                self.merges
                    .iter()
                    .find(|merge| merge.contains(cell))
                    .copied()
                    .unwrap_or_else(|| CellRange::new(cell, cell)),
            )
        };
        let started = response.drag_started_by(egui::PointerButton::Primary);
        let current = response.interact_pointer_pos().and_then(|pos| {
            if (started || self.selection.dragging) && area.is_positive() {
                cell_at(area.clamp(pos))
            } else {
                cell_at(pos)
            }
        });
        let first = if started {
            ui.input(|input| input.pointer.press_origin())
                .and_then(cell_at)
        } else if response.clicked() {
            current
        } else {
            None
        };
        if let Some(target) = first {
            self.select_target(ui.ctx(), target);
            self.selection.dragging = started;
        }
        if self.selection.dragging {
            if current.is_some_and(|target| self.selection.extend(target, &self.merges)) {
                self.selection_changed();
            }
            if response.drag_stopped() || !ui.input(|input| input.pointer.primary_down()) {
                self.selection.dragging = false;
            }
        }

        self.paint_sheet_selection(
            ui,
            key,
            clip_origin,
            pixels_per_point,
            frozen_width,
            frozen_height,
        );
    }

    pub(super) fn handle_selection_shortcuts(&mut self, ctx: &egui::Context) {
        if self.selection.ranges.is_empty()
            || self.search_input_has_focus
            || (self.search_active && self.search_input_focus_requested)
        {
            return;
        }
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.clear_selection();
            return;
        }
        let should_copy = ctx.input_mut(|input| {
            if let Some(index) = input
                .events
                .iter()
                .position(|event| matches!(event, egui::Event::Copy))
            {
                input.events.remove(index);
                true
            } else {
                false
            }
        });
        if should_copy {
            self.copy_selection_with_feedback(ctx);
        }
    }

    fn copy_selected_text(text: &str, expected: Option<u32>) -> Result<(), String> {
        if let Ok(_clipboard) = open::open(3) {
            // The render worker may have been busy when Ctrl+C was pressed.
            // Check under the clipboard lock so a newer copy always wins.
            if clipboard_sequence_number() != expected {
                return Err(t!("operations.error_clipboard").to_string());
            }
            if formats::Unicode.write_clipboard(&text).is_ok() {
                return Ok(());
            }
        }
        Err(t!("operations.error_clipboard").to_string())
    }

    pub(super) fn copy_selection_with_feedback(&mut self, ctx: &egui::Context) {
        self.selection_generation = self.selection_generation.wrapping_add(1);
        self.copy_feedback_until = None;
        self.copy_error = None;
        self.copy_sequence = clipboard_sequence_number();
        let sent = self.worker.as_ref().is_some_and(|worker| {
            worker.request_copy(
                self.selection_generation,
                self.selected_sheet,
                self.selection.ranges.clone(),
            )
        });
        if !sent {
            self.copy_sequence = None;
            self.update_copy_feedback(ctx, Err(t!("operations.error_clipboard").to_string()));
        }
    }

    pub(super) fn finish_copy(&mut self, ctx: &egui::Context, result: Result<String, String>) {
        let expected = self.copy_sequence.take();
        self.update_copy_feedback(
            ctx,
            result.and_then(|text| Self::copy_selected_text(&text, expected)),
        );
    }

    pub(super) fn update_copy_feedback(&mut self, ctx: &egui::Context, result: Result<(), String>) {
        self.copy_feedback_until = None;
        self.copy_error = None;
        match result {
            Ok(()) => {
                self.copy_feedback_until = Some(Instant::now() + COPY_FEEDBACK);
                ctx.request_repaint();
                ctx.request_repaint_after(COPY_FEEDBACK);
            }
            Err(error) => {
                let duration = Duration::from_secs(3);
                self.copy_error = Some((Instant::now() + duration, error));
                ctx.request_repaint();
                ctx.request_repaint_after(duration);
            }
        }
    }

    fn paint_sheet_selection(
        &self,
        ui: &egui::Ui,
        key: RenderKey,
        clip_origin: egui::Pos2,
        pixels_per_point: f32,
        frozen_width: f32,
        frozen_height: f32,
    ) {
        let painter = ui.painter();
        let Some(texture) = &self.texture else { return };
        let grid = &texture.geometry;
        let scale = self.zoom / pixels_per_point.max(0.5);
        for selection in &self.selection.ranges {
            let x_segments = visible_axis_segments(
                grid.col_x(selection.start.col),
                grid.col_x(selection.end.col + 1),
                frozen_width,
                key.viewport.x,
                key.viewport.width,
            );
            let y_segments = visible_axis_segments(
                grid.row_y(selection.start.row),
                grid.row_y(selection.end.row + 1),
                frozen_height,
                key.viewport.y,
                key.viewport.height,
            );
            for (left, right) in &x_segments {
                for (top, bottom) in &y_segments {
                    let rect = egui::Rect::from_min_max(
                        clip_origin + egui::vec2(left * scale, top * scale),
                        clip_origin + egui::vec2(right * scale, bottom * scale),
                    )
                    .intersect(ui.clip_rect());
                    if rect.is_positive() {
                        paint_selection(painter, rect);
                    }
                }
            }
        }
    }
}

fn point_in_sheet(
    pos: egui::Pos2,
    clip_rect: egui::Rect,
    key: RenderKey,
    zoom: f32,
    pixels_per_point: f32,
    frozen_width: f32,
    frozen_height: f32,
) -> Option<(f32, f32)> {
    if !clip_rect.contains(pos) {
        return None;
    }
    let scale = zoom / pixels_per_point.max(0.5);
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let local = (pos - clip_rect.min) / scale;
    let x = if local.x < frozen_width {
        local.x
    } else {
        key.viewport.x + local.x
    };
    let y = if local.y < frozen_height {
        local.y
    } else {
        key.viewport.y + local.y
    };
    Some((x, y))
}

fn visible_axis_segments(
    start: f32,
    end: f32,
    frozen: f32,
    scroll: f32,
    visible_extent: f32,
) -> Vec<(f32, f32)> {
    let mut segments = Vec::with_capacity(2);
    if start < frozen {
        let left = start.max(0.0);
        let right = end.min(frozen).min(visible_extent);
        if right > left {
            segments.push((left, right));
        }
    }
    if end > frozen {
        let left = (start.max(frozen) - scroll).max(frozen);
        let right = (end - scroll).min(visible_extent);
        if right > left {
            segments.push((left, right));
        }
    }
    segments
}

fn paint_selection(painter: &egui::Painter, rect: egui::Rect) {
    painter.rect(
        rect,
        1.0,
        GREEN.gamma_multiply(0.14),
        egui::Stroke::new(2.0, GREEN),
        egui::StrokeKind::Inside,
    );
}

#[cfg(test)]
mod tests {
    use super::{point_in_sheet, visible_axis_segments};
    use crate::xlsx_viewer::viewer_app::RenderKey;
    use betteroffice_xlsx::Viewport;
    use eframe::egui;

    #[test]
    fn pointer_coordinates_account_for_zoom_scroll_and_frozen_panes() {
        let clip = egui::Rect::from_min_size(egui::pos2(100.0, 200.0), egui::vec2(400.0, 300.0));
        let key = RenderKey {
            sheet_index: 0,
            viewport: Viewport {
                x: 100.0,
                y: 80.0,
                width: 200.0,
                height: 150.0,
            },
            zoom: 2.0,
        };

        assert_eq!(
            point_in_sheet(egui::pos2(120.0, 220.0), clip, key, 2.0, 1.0, 60.0, 40.0,),
            Some((10.0, 10.0)),
        );
        assert_eq!(
            point_in_sheet(egui::pos2(230.0, 290.0), clip, key, 2.0, 1.0, 60.0, 40.0,),
            Some((165.0, 125.0)),
        );
    }

    #[test]
    fn selected_range_is_split_across_frozen_and_scrolling_panes() {
        assert_eq!(
            visible_axis_segments(20.0, 180.0, 60.0, 100.0, 300.0),
            [(20.0, 60.0), (60.0, 80.0)]
        );
    }

    #[test]
    fn offscreen_body_ranges_do_not_paint_over_frozen_panes() {
        assert!(visible_axis_segments(80.0, 120.0, 60.0, 100.0, 300.0).is_empty());
    }
}
