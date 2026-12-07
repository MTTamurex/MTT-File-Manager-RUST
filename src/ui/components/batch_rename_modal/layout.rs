use crate::app::batch_rename::PreviewRow;
use eframe::egui::{self, Color32, RichText};
use rust_i18n::t;

const DEFAULT_WIDTH: f32 = 600.0;
const MIN_WIDTH: f32 = 520.0;
pub(super) const COLUMN_GAP: f32 = 8.0;
pub(super) const NUMBER_WIDTH: f32 = 28.0;
pub(super) const BUTTON_HEIGHT: f32 = 34.0;
pub(super) const FILE_ROW_HEIGHT: f32 = 22.0;
const FOOTER_GAP_ABOVE: f32 = 6.0;
const FOOTER_GAP_BELOW: f32 = 4.0;
const FOOTER_SEPARATOR: f32 = 1.0;

pub(super) fn max_width(ctx: &egui::Context) -> f32 {
    (ctx.content_rect().width() * 0.9).floor().max(1.0)
}

pub(super) fn initial_width(
    ctx: &egui::Context,
    rows: &[PreviewRow],
    frame_width: f32,
    cap: f32,
) -> f32 {
    let style = ctx.global_style();
    let mut scroll = style.spacing.scroll;
    scroll.floating = false;
    let overhead = frame_width + scroll.allocated_width() + NUMBER_WIDTH + 2.0 * COLUMN_GAP + 8.0;
    let font = egui::TextStyle::Body.resolve(&style);
    let widest = ctx.fonts_mut(|fonts| {
        let mut widest = 0.0_f32;
        for name in rows.iter().flat_map(|row| [&row.old_name, &row.new_name]) {
            let width = fonts
                .layout_no_wrap(name.clone(), font.clone(), Color32::WHITE)
                .size()
                .x;
            widest = widest.max(width);
            if widest * 2.0 + overhead >= cap {
                break;
            }
        }
        widest
    });
    (widest * 2.0 + overhead).max(DEFAULT_WIDTH).min(cap)
}

pub(super) fn constrain_width<'a>(
    window: egui::Window<'a>,
    cap: f32,
    opening_width: Option<f32>,
) -> egui::Window<'a> {
    match opening_width {
        // egui remembers the resize state by window ID. Clamp it on opening so
        // the new batch starts at its own width, then allow resizing again.
        Some(width) => window
            .default_width(width)
            .min_width(width)
            .max_width(width),
        None => window.min_width(MIN_WIDTH.min(cap)).max_width(cap),
    }
}

pub(super) fn constrain_height<'a>(
    window: egui::Window<'a>,
    ctx: &egui::Context,
    opening: bool,
) -> egui::Window<'a> {
    let cap = (ctx.content_rect().height() * 0.94).floor().max(1.0);
    let default = 660.0_f32.min(cap);
    if opening {
        window
            .default_height(default)
            .min_height(default)
            .max_height(default)
    } else {
        window
            .min_height(380.0_f32.min(cap))
            .max_height(800.0_f32.min(cap))
    }
}

pub(super) fn scroll_body<R>(
    ui: &mut egui::Ui,
    opening: bool,
    warning_rows: usize,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let row_spacing = ui.spacing().item_spacing.y;
    let warnings_height =
        warning_rows as f32 * (ui.text_style_height(&egui::TextStyle::Body) + row_spacing);
    let footer_height = BUTTON_HEIGHT
        + FOOTER_GAP_ABOVE
        + FOOTER_GAP_BELOW
        + FOOTER_SEPARATOR
        + 3.0 * row_spacing
        + warnings_height;
    let body_height = (ui.available_height() - footer_height).max(0.0);
    let scroll = egui::ScrollArea::vertical()
        .id_salt("batch_rename_body")
        .max_height(body_height)
        .min_scrolled_height(0.0)
        .auto_shrink([false, true]);
    let scroll = if opening {
        scroll.vertical_scroll_offset(0.0)
    } else {
        scroll
    };
    let output = scroll.show(ui, body);
    ui.add_space(FOOTER_GAP_ABOVE);
    ui.add(egui::Separator::default().spacing(FOOTER_SEPARATOR));
    ui.add_space(FOOTER_GAP_BELOW);
    output.inner
}

/// Called after the controls and order heading. Both lists get the same
/// space for file rows; the preview also needs room for its column headings.
pub(super) fn list_heights(ui: &egui::Ui, section_gap: f32, count: usize) -> (f32, f32) {
    let spacing = ui.spacing().item_spacing.y;
    let preview_title = ui.spacing().interact_size.y.max(section_gap);
    let row_height = FILE_ROW_HEIGHT.max(section_gap) + spacing;
    let preview_header = row_height;
    let reserved = preview_title + preview_header + 2.0 * section_gap + 3.0 * spacing;
    let content_height = row_height * count as f32;
    let rows_height = ((ui.available_height() - reserved) / 2.0)
        .floor()
        .min(content_height)
        .max(48.0);
    (rows_height, rows_height + preview_header)
}

pub(super) fn footer_warnings(ui: &mut egui::Ui, conflict_count: usize, timed_out: bool) {
    let color = Color32::from_rgb(220, 160, 0);
    if conflict_count > 0 {
        ui.add(filename_label(
            RichText::new(t!("batch_rename.conflict_warning", count = conflict_count)).color(color),
        ));
    }
    if timed_out {
        ui.add(filename_label(
            RichText::new(t!("batch_rename.destination_check_timeout")).color(color),
        ));
    }
}

pub(super) fn filename_label(text: impl Into<egui::WidgetText>) -> egui::Label {
    // egui supplies a tooltip with the original text for elided labels.
    egui::Label::new(text).truncate().halign(egui::Align::Min)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::batch_rename::BatchRenameState;
    use crate::ui::components::batch_rename_modal::{
        preview, render_buttons, render_controls, render_reorderable_list,
    };
    use std::path::PathBuf;

    #[test]
    fn preview_and_order_keep_equal_space_for_file_rows() {
        for viewport_height in [460.0, 700.0] {
            let ctx = egui::Context::default();
            ctx.global_style_mut(|style| style.animation_time = 0.0);
            let viewport =
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, viewport_height));
            let mut state = BatchRenameState::new(
                (0..7)
                    .map(|i| PathBuf::from(format!("file{i}.txt")))
                    .collect(),
            );
            let rows = state.initial_preview(|_, name| name);
            for frame in 0..4 {
                let mut order_rows = 0.0..0.0;
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(viewport),
                        ..Default::default()
                    },
                    |ui| {
                        let window = egui::Window::new("equal list heights")
                            .title_bar(false)
                            .default_width(DEFAULT_WIDTH)
                            .frame(egui::Frame::new().inner_margin(egui::Margin {
                                left: 24,
                                right: 24,
                                top: 20,
                                bottom: 16,
                            }));
                        constrain_height(window, ui.ctx(), frame == 0).show(ui.ctx(), |ui| {
                            ui.spacing_mut().scroll.floating = false;
                            scroll_body(ui, frame == 0, 0, |ui| {
                                ui.heading("Batch rename");
                                ui.add_space(14.0);
                                render_controls(ui, &mut state);
                                ui.add_space(6.0);
                                ui.separator();
                                ui.add_space(4.0);
                                ui.label("Rename order");
                                ui.add_space(2.0);
                                let gap = ui.text_style_height(&egui::TextStyle::Body);
                                let (order_height, preview_height) =
                                    list_heights(ui, gap, rows.len());
                                let order_top = ui.next_widget_position().y;
                                render_reorderable_list(ui, &mut state, &rows, order_height);
                                let order_end = ui.next_widget_position().y;
                                order_rows = order_top..order_end;
                                let order_used = order_end - order_top;
                                ui.add_space(gap);
                                ui.horizontal(|ui| {
                                    ui.label("Preview");
                                    ui.checkbox(
                                        &mut state.edit_individually,
                                        "Edit names individually",
                                    );
                                });
                                ui.add_space(gap);
                                let preview_top = ui.next_widget_position().y;
                                preview::render(ui, &mut state, &rows, preview_height);
                                let preview_used = ui.next_widget_position().y - preview_top;

                                if frame >= 2 {
                                    let header =
                                        FILE_ROW_HEIGHT.max(gap) + ui.spacing().item_spacing.y;
                                    assert!((preview_used - header - order_used).abs() <= 1.0);
                                    if viewport_height == 700.0 {
                                        assert!(order_used >= 6.0 * FILE_ROW_HEIGHT);
                                    }
                                }
                            });
                            render_buttons(ui, true, "Rename");
                        });
                    },
                );
                if frame >= 2 {
                    let (mut visible_order, mut visible_preview) = (0_usize, 0_usize);
                    for shape in &output.shapes {
                        let egui::Shape::Text(text) = &shape.shape else {
                            continue;
                        };
                        if text.pos.y < shape.clip_rect.top()
                            || text.pos.y + text.galley.size().y > shape.clip_rect.bottom()
                        {
                            continue;
                        }
                        let name = text.galley.text();
                        if order_rows.contains(&text.pos.y)
                            && rows.iter().any(|row| row.old_name == name)
                        {
                            visible_order += 1;
                        } else if rows.iter().any(|row| row.new_name == name) {
                            visible_preview += 1;
                        }
                    }
                    assert!(
                        visible_preview.abs_diff(visible_order) <= 1,
                        "too few preview rows: {visible_preview}; order: {visible_order}"
                    );
                    let minimum = if viewport_height == 700.0 { 6 } else { 2 };
                    assert!(
                        visible_preview >= minimum,
                        "{viewport_height}: {visible_preview} rows"
                    );
                }
            }
        }
    }

    #[test]
    fn preview_fits_the_width_cap_and_the_next_batch_opens_compact() {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        let id = egui::Id::new("batch_rename_layout_test");

        for stem in ["wide name ".repeat(24), "file".to_owned()] {
            let sources = (0..12)
                .map(|i| PathBuf::from(format!("{stem}{i}.txt")))
                .collect();
            let mut state = BatchRenameState::new(sources);
            let rows = state.initial_preview(|_, name| name);
            let mut opening = true;
            let mut last_rect = egui::Rect::NOTHING;
            for frame in 0..4 {
                state.edit_individually = frame == 3;
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(viewport),
                        ..Default::default()
                    },
                    |ui| {
                        let cap = max_width(ui.ctx());
                        let initial = opening.then(|| initial_width(ui.ctx(), &rows, 0.0, cap));
                        let window = egui::Window::new("")
                            .id(id)
                            .title_bar(false)
                            .frame(egui::Frame::NONE);
                        constrain_width(window, cap, initial).show(ui.ctx(), |ui| {
                            ui.spacing_mut().scroll.floating = false;
                            render_controls(ui, &mut state);
                            render_reorderable_list(ui, &mut state, &rows, 140.0);
                            preview::render(ui, &mut state, &rows, 140.0);
                        });
                        opening = false;
                    },
                );
                last_rect = ctx.memory(|memory| memory.area_rect(id)).unwrap();
                if stem.len() > 100 && frame >= 2 {
                    assert!(
                        last_rect.width() <= 901.0,
                        "window exceeds width cap: {last_rect:?}"
                    );
                    let bar_left = last_rect.right() - ctx.global_style().spacing.scroll.bar_width;
                    let mut found_elided = false;
                    for shape in &output.shapes {
                        if let egui::Shape::Text(text) = &shape.shape {
                            if text.galley.text().starts_with(&stem)
                                && text.galley.text().ends_with(".txt")
                            {
                                found_elided |= text.galley.elided;
                                let painted_right = (text.pos.x + text.galley.size().x)
                                    .min(shape.clip_rect.right());
                                assert!(
                                    painted_right <= bar_left,
                                    "name ends at {painted_right}, scrollbar starts at {bar_left}"
                                );
                            }
                        }
                    }
                    assert!(
                        found_elided,
                        "long names should be truncated in the preview"
                    );
                }
            }
            if stem == "file" {
                assert_eq!(
                    last_rect.width(),
                    DEFAULT_WIDTH,
                    "last batch size was reused"
                );
            }
        }
    }

    #[test]
    fn action_buttons_stay_visible_when_the_body_scrolls_in_a_short_window() {
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 260.0));
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut state = BatchRenameState::new(
            (0..12)
                .map(|i| PathBuf::from(format!("file{i}.txt")))
                .collect(),
        );
        let rows = state.initial_preview(|_, name| name);
        let mut last_line = egui::Rect::NOTHING;
        let mut body_clip = egui::Rect::NOTHING;
        let expected_warnings = [
            t!("batch_rename.conflict_warning", count = 2),
            t!("batch_rename.destination_check_timeout"),
        ];
        let mut button_top = 0.0;
        let mut opening = true;
        for frame in 0..16 {
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(viewport),
                    time: Some(frame as f64 * 0.1),
                    ..Default::default()
                },
                |ui| {
                    let id = egui::Id::new("short_batch_rename_test");
                    let window = egui::Window::new("")
                        .id(id)
                        .title_bar(false)
                        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                        .frame(egui::Frame::new().inner_margin(egui::Margin {
                            left: 24,
                            right: 24,
                            top: 20,
                            bottom: 16,
                        }));
                    let window = constrain_height(window, ui.ctx(), opening);
                    let result =
                        constrain_width(window, max_width(ui.ctx()), None).show(ui.ctx(), |ui| {
                            ui.spacing_mut().scroll.floating = false;
                            scroll_body(ui, opening, 2, |ui| {
                                ui.heading("Batch rename");
                                render_controls(ui, &mut state);
                                let gap = ui.text_style_height(&egui::TextStyle::Body);
                                let (order, preview) = list_heights(ui, gap, rows.len());
                                render_reorderable_list(ui, &mut state, &rows, order);
                                preview::render(ui, &mut state, &rows, preview);
                                let end = ui.label("End of preview");
                                if frame == 2 {
                                    end.scroll_to_me(Some(egui::Align::BOTTOM));
                                }
                                last_line = end.rect;
                                body_clip = ui.clip_rect();
                            });
                            footer_warnings(ui, 2, true);
                            let (apply, cancel) = render_buttons(ui, true, "Rename");
                            button_top = apply.rect.top().min(cancel.rect.top());
                            for button in [apply, cancel] {
                                assert!(ui.clip_rect().contains_rect(button.rect));
                                assert!(viewport.contains_rect(button.rect));
                            }
                        });
                    if let Some(result) = result {
                        assert!(result.response.rect.height() <= 245.0);
                    }
                    opening = false;
                },
            );
            if frame >= 1 {
                let mut visible_warnings = 0;
                for shape in &output.shapes {
                    if let egui::Shape::Text(text) = &shape.shape {
                        if expected_warnings
                            .iter()
                            .any(|warning| warning == text.galley.text())
                        {
                            let bottom = text.pos.y + text.galley.size().y;
                            assert!(text.pos.y >= shape.clip_rect.top());
                            assert!(bottom <= shape.clip_rect.bottom().min(button_top));
                            visible_warnings += 1;
                        }
                    }
                }
                assert_eq!(visible_warnings, expected_warnings.len());
            }
        }
        assert!(
            body_clip.contains_rect(last_line),
            "end of preview {last_line:?} must be reachable in {body_clip:?}"
        );
    }
}
