use super::{layout, reorder, settings_ui, validation, SettingsIcon};
use crate::app::batch_rename::{BatchRenameState, PreviewRow, PreviewStatus};
use crate::ui::theme::{self, SettingsColors};
use eframe::egui::{self, Rect, RichText, Sense, Stroke};
use rust_i18n::t;

pub(super) fn render(
    ui: &mut egui::Ui,
    state: &mut BatchRenameState,
    rows: &[PreviewRow],
    opening: bool,
    parameters_changed: bool,
) -> bool {
    let toolbar_size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y.max(28.0));
    let mut changed = ui
        .allocate_ui_with_layout(
            toolbar_size,
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                let mut changed = false;
                if settings_ui::icon_button(
                    ui,
                    SettingsIcon::Sort,
                    &t!("secondary_toolbar.reverse_order"),
                )
                .clicked()
                {
                    state.dragging_idx = None;
                    state.sources.reverse();
                    changed = true;
                }
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                let edit_label = t!("batch_rename.edit_individually");
                let show_title = ui.available_width() >= 25.0 * layout::text_height(ui);
                changed |= if show_title {
                    let edited = ui
                        .checkbox(&mut state.edit_individually, edit_label.as_ref())
                        .changed();
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(t!("batch_rename.preview"))
                                .size(16.0)
                                .strong()
                                .color(theme::settings_colors(ui.ctx()).text),
                        );
                    });
                    edited
                } else {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.checkbox(&mut state.edit_individually, edit_label.as_ref())
                            .on_hover_text(edit_label.as_ref())
                            .changed()
                    })
                    .inner
                };
                changed
            },
        )
        .inner;

    let stale = parameters_changed || changed;
    ui.add_space(8.0);
    let colors = theme::settings_colors(ui.ctx());
    changed |= egui::Frame::new()
        .fill(colors.content)
        .stroke(Stroke::new(1.0, colors.card_border))
        .corner_radius(TABLE_RADIUS)
        .show(ui, |ui| table(ui, state, rows, opening, stale))
        .inner;
    changed
}

fn table(
    ui: &mut egui::Ui,
    state: &mut BatchRenameState,
    rows: &[PreviewRow],
    opening: bool,
    stale: bool,
) -> bool {
    let colors = theme::settings_colors(ui.ctx());
    let main_height = (layout::text_height(ui) + 18.0)
        .max(ui.spacing().interact_size.y + 6.0)
        .max(32.0);
    // The virtual list needs equal-height rows. Reserve the extra line only
    // when a manual name differs from the effective destination.
    let has_normalized_names = state.edit_individually
        && rows.iter().any(|row| {
            state
                .individual_names
                .get(&row.source)
                .is_some_and(|manual| manual != &row.new_name)
        });
    let row_height = main_height
        + if has_normalized_names {
            layout::text_height(ui)
        } else {
            0.0
        };
    let width = ui.available_width();
    let scrollbar = ui.spacing().scroll.allocated_width();
    let columns = Columns::new((width - scrollbar).max(0.0), layout::text_height(ui));
    let (header, _) = ui.allocate_exact_size(egui::vec2(width, main_height + 2.0), Sense::hover());
    let top = TABLE_RADIUS.saturating_sub(1);
    ui.painter().rect_filled(
        header,
        egui::CornerRadius {
            nw: top,
            ne: top,
            sw: 0,
            se: 0,
        },
        colors.sidebar,
    );
    let [handle, old, new, status] = columns.cells(header);
    let reorder_label = t!("batch_rename.reorder");
    ui.interact(handle, ui.id().with("reorder_heading"), Sense::hover())
        .on_hover_text(reorder_label);
    ui.interact(status, ui.id().with("status_heading"), Sense::hover())
        .on_hover_text(t!("batch_rename.status"));
    let heading = |text| filename_label(RichText::new(text).color(colors.secondary));
    put_left(ui, handle, heading(t!("batch_rename.col_num")));
    put_left(ui, old, heading(t!("batch_rename.col_original")));
    put_left(
        ui,
        new.with_min_x(new.left() + ARROW_WIDTH),
        heading(t!("batch_rename.col_new")),
    );
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("batch_rename_table")
        .content_margin(egui::Margin::ZERO)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
        .auto_shrink([false; 2])
        .max_height(ui.available_height().max(0.0))
        .min_scrolled_height(0.0);
    let jump_to_row = if opening {
        scroll = scroll.vertical_scroll_offset(0.0);
        state.scroll_to_row = None;
        None
    } else {
        state.scroll_to_row.take()
    };
    let enabled = ui.is_enabled();
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let released = ui.input(|i| !i.pointer.primary_down());
    let mut drop_at = None;
    let mut keyboard_move = None;
    let mut changed = false;

    ui.scope(|ui| {
        settings_ui::use_text_field_colors(ui);
        ui.visuals_mut().clip_rect_margin = 0.0;
        // The scrollbar track blends into the table instead of a dark gutter.
        ui.visuals_mut().extreme_bg_color = colors.content;
        let widgets = &mut ui.visuals_mut().widgets;
        for widget in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ] {
            widget.corner_radius = egui::CornerRadius::same(6);
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let metrics_id = ui.id().with("batch_rename_row_metrics");
        if let Some(index) = jump_to_row {
            scroll = scroll.vertical_scroll_offset(index as f32 * row_height);
        } else if !opening {
            if let Some((previous_height, offset)) =
                ui.data(|data| data.get_temp::<(f32, f32)>(metrics_id))
            {
                if previous_height != row_height {
                    // Keep the same top row when a normalized name adds a second line.
                    scroll = scroll.vertical_scroll_offset(offset * row_height / previous_height);
                }
            }
        }
        let output = scroll.show_rows(ui, row_height, rows.len(), |ui, range| {
            let viewport = ui.clip_rect();
            ui.set_min_width(columns.width);
            for index in range {
                let row = &rows[index];
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(columns.width, row_height), Sense::hover());
                let active = state.dragging_idx == Some(index);
                let hovered = response.contains_pointer();
                if active || hovered {
                    let fill = if active {
                        ui.visuals().selection.bg_fill
                    } else {
                        colors.control_hover
                    };
                    ui.painter().rect_filled(rect, 0.0, fill);
                } else {
                    crate::ui::list_stripes::paint(ui, rect, index);
                }
                let main = Rect::from_min_size(rect.min, egui::vec2(rect.width(), main_height));
                let [handle_rect, old, new, status] = columns.cells(main);
                let id = ui.id().with(&row.source);
                let handle = reorder::handle(ui, handle_rect, id.with("handle"));
                if handle.drag_started() && enabled && !stale {
                    state.dragging_idx = Some(index);
                }
                if handle.has_focus() && enabled && !stale && state.dragging_idx.is_none() {
                    let offset = reorder::keyboard_offset(ui);
                    if let Some(next) = index
                        .checked_add_signed(offset)
                        .filter(|&next| offset != 0 && next < rows.len())
                    {
                        keyboard_move = Some((index, next));
                        let target = rect.translate(egui::vec2(0.0, offset as f32 * row_height));
                        if !viewport.contains_rect(target) {
                            ui.scroll_to_rect(target, None);
                        }
                    }
                }
                if let Some(pointer) = pointer.filter(|&p| {
                    state.dragging_idx.is_some() && reorder::row_is_target(p, rect, viewport)
                }) {
                    let after = pointer.y >= rect.center().y;
                    drop_at = Some(index + usize::from(after));
                    let y = if after { rect.bottom() } else { rect.top() };
                    ui.painter()
                        .hline(rect.x_range(), y, Stroke::new(2.0, colors.accent));
                }
                put_left(
                    ui,
                    old,
                    filename_label(RichText::new(&row.old_name).color(colors.text)),
                );
                paint_arrow(ui, new, colors.secondary);
                let new = new.with_min_x(new.left() + ARROW_WIDTH);
                let edited = new_name(ui, new, id.with("name"), row, state, &colors);
                if has_normalized_names
                    && !edited
                    && state
                        .individual_names
                        .get(&row.source)
                        .is_some_and(|manual| manual != &row.new_name)
                {
                    let effective = Rect::from_min_max(
                        egui::pos2(new.left(), new.bottom()),
                        egui::pos2(new.right(), rect.bottom()),
                    );
                    put_left(
                        ui,
                        effective,
                        filename_label(RichText::new(&row.new_name).color(colors.secondary)),
                    );
                }
                changed |= edited;
                let status_value = if edited || stale {
                    PreviewStatus::Checking
                } else {
                    row.status
                };
                validation::indicator(ui, status, id.with("status"), status_value, &colors);
            }
            if let Some(pointer) = pointer.filter(|_| state.dragging_idx.is_some() && !released) {
                let delta = reorder::scroll_delta(pointer, viewport);
                if delta != 0.0 {
                    ui.scroll_with_delta_animation(
                        egui::vec2(0.0, -delta),
                        egui::style::ScrollAnimation::none(),
                    );
                    ui.ctx().request_repaint();
                }
            }
        });
        ui.data_mut(|data| data.insert_temp(metrics_id, (row_height, output.state.offset.y)));
    });

    if let Some((index, next)) = keyboard_move {
        state.sources.swap(index, next);
        changed = true;
    }
    if released {
        changed |= reorder::finish_drop(&mut state.sources, &mut state.dragging_idx, drop_at);
    }
    changed
}

const TABLE_RADIUS: u8 = 10;
/// Room for the arrow that leads into each new name.
const ARROW_WIDTH: f32 = 22.0;

struct Columns {
    width: f32,
    widths: [f32; 4],
}

impl Columns {
    fn new(width: f32, em: f32) -> Self {
        let handle = (em * 2.0).min(width * 0.12);
        let status = (em * 2.4).min(width * 0.12);
        let name = (width - handle - status) / 2.0;
        Self {
            width,
            widths: [handle, name, name, status],
        }
    }

    fn cells(&self, rect: Rect) -> [Rect; 4] {
        let mut x = rect.left();
        self.widths.map(|width| {
            let padding = 6.0_f32.min(width / 3.0);
            let cell = Rect::from_min_max(
                egui::pos2(x + padding, rect.top() + 2.0),
                egui::pos2(x + width - padding, rect.bottom() - 2.0),
            );
            x += width;
            cell
        })
    }
}

/// Places `widget` at the left of `rect`, vertically centred.
fn put_left(ui: &mut egui::Ui, rect: Rect, widget: impl egui::Widget) -> egui::Response {
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| ui.add(widget),
    )
    .inner
}

fn paint_arrow(ui: &egui::Ui, cell: Rect, color: egui::Color32) {
    let y = cell.center().y;
    let (start, end) = (cell.left() + 2.0, cell.left() + 12.0);
    let stroke = Stroke::new(1.2, color);
    let painter = ui.painter();
    painter.hline(start..=end, y, stroke);
    painter.line_segment([egui::pos2(end - 3.5, y - 3.5), egui::pos2(end, y)], stroke);
    painter.line_segment([egui::pos2(end - 3.5, y + 3.5), egui::pos2(end, y)], stroke);
}

fn filename_label(text: impl Into<egui::WidgetText>) -> egui::Label {
    egui::Label::new(text).truncate().halign(egui::Align::Min)
}

fn new_name(
    ui: &mut egui::Ui,
    rect: Rect,
    id: egui::Id,
    row: &PreviewRow,
    state: &mut BatchRenameState,
    colors: &SettingsColors,
) -> bool {
    if !state.edit_individually {
        let color = if row.new_name == row.old_name {
            colors.text
        } else {
            colors.accent
        };
        put_left(
            ui,
            rect,
            filename_label(RichText::new(&row.new_name).color(color)),
        );
        return false;
    }
    let manual = state.individual_names.get(&row.source);
    let mut name = manual.unwrap_or(&row.new_name).clone();
    let response = put_left(
        ui,
        rect,
        egui::TextEdit::singleline(&mut name)
            .id(id)
            .margin(egui::vec2(8.0, 4.0))
            .desired_width(rect.width())
            .text_color(if manual.is_some() {
                colors.accent
            } else {
                colors.text
            }),
    );
    if response.changed() {
        state.individual_names.insert(row.source.clone(), name);
        return true;
    }
    response.on_hover_text(&row.new_name);
    false
}
