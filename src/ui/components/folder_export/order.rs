//! Right panel: the exported columns in report order, reorderable by drag or
//! keyboard, with a collapsible preview of the report header below.
use super::chrome::{self, SECONDARY_SIZE};
use super::*;
use crate::ui::components::settings_ui::{self as kit, SettingsIcon};
use crate::ui::theme;
use egui::{Rect, RichText, Sense, Stroke};

const ROW_HEIGHT: f32 = 32.0;
const ROW_GAP: f32 = 4.0;
const HANDLE_WIDTH: f32 = 24.0;
const AUTO_SCROLL_MARGIN: f32 = 24.0;

pub(super) fn render(ui: &mut egui::Ui, state: &mut FolderExportState) {
    let colors = theme::settings_colors(ui.ctx());
    let exported = state.options.exported_indices();
    chrome::panel_title(ui, &t!("export_listing.order"));
    ui.label(
        RichText::new(t!(
            "export_listing.columns_selected",
            count = exported.len()
        ))
        .color(colors.secondary),
    );
    ui.add_space(6.0);

    // The list takes the height the preview section left over last frame.
    let preview_height_id = egui::Id::new("folder_export_preview_height");
    let preview_height = ui
        .data(|data| data.get_temp::<f32>(preview_height_id))
        .unwrap_or(80.0);
    let list_height = ui.available_height() - preview_height;
    if list_height >= 3.0 * (ROW_HEIGHT + ROW_GAP) {
        egui::ScrollArea::vertical()
            .id_salt("export_order_list")
            .max_height(list_height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.set_width(ui.available_width() - 4.0);
                rows(ui, state, &exported);
            });
        below_list(ui, state, preview_height_id);
    } else {
        // Too short for a list of its own beside the preview: one scroll
        // keeps every part of the panel reachable.
        egui::ScrollArea::vertical()
            .id_salt("export_order_panel")
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                ui.set_width(ui.available_width() - 4.0);
                rows(ui, state, &exported);
                below_list(ui, state, preview_height_id);
            });
    }
}

/// The reorder hint and the preview; records their height for the next frame.
fn below_list(ui: &mut egui::Ui, state: &FolderExportState, preview_height_id: egui::Id) {
    let colors = theme::settings_colors(ui.ctx());
    let top = ui.cursor().top();
    ui.add_space(4.0);
    ui.label(
        RichText::new(t!("export_listing.reorder_hint"))
            .size(SECONDARY_SIZE)
            .color(colors.secondary),
    );
    chrome::group_rule(ui);
    super::preview::render(ui, &state.options);
    let height = ui.min_rect().bottom() - top;
    ui.data_mut(|data| data.insert_temp(preview_height_id, height));
}

fn rows(ui: &mut egui::Ui, state: &mut FolderExportState, exported: &[usize]) {
    let colors = theme::settings_colors(ui.ctx());
    let mut dragging = ui.data(|data| data.get_temp::<usize>(drag_id()));
    let pointer = ui.ctx().pointer_interact_pos();
    let (released, down) =
        ui.input(|input| (input.pointer.any_released(), input.pointer.any_down()));
    if !released && !down {
        // The button went up where this panel did not see it (another window, a closed dialog).
        dragging = None;
    }
    let viewport = ui.clip_rect();
    let mut drop_slot = None;
    let mut keyboard_move = None;
    let mut remove = None;
    ui.spacing_mut().item_spacing.y = ROW_GAP;

    for (position, &index) in exported.iter().enumerate() {
        let column = &state.options.columns[index];
        let id = ui
            .id()
            .with(("export_order_row", format!("{:?}", column.field)));
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW_HEIGHT), Sense::hover());
        let fill = if dragging == Some(position) {
            ui.visuals().selection.bg_fill
        } else if response.contains_pointer() {
            colors.control_hover
        } else {
            colors.card
        };
        ui.painter().rect(
            rect,
            6.0,
            fill,
            Stroke::new(1.0, colors.card_border),
            egui::StrokeKind::Inside,
        );

        let handle_rect = Rect::from_min_size(rect.min, egui::vec2(HANDLE_WIDTH, rect.height()));
        let handle = handle(ui, handle_rect, id.with("handle"));
        if handle.drag_started() {
            dragging = Some(position);
        }
        if handle.has_focus() && dragging.is_none() {
            let offset = keyboard_offset(ui);
            if offset < 0 && position > 0 {
                keyboard_move = Some((position, position - 1));
            } else if offset > 0 && position + 1 < exported.len() {
                keyboard_move = Some((position, position + 2));
            }
        }
        if let Some(pointer) = pointer.filter(|&p| {
            dragging.is_some()
                && viewport.contains(p)
                && rect.expand2(egui::vec2(0.0, ROW_GAP / 2.0)).contains(p)
        }) {
            let after = pointer.y >= rect.center().y;
            drop_slot = Some(position + usize::from(after));
            let y = if after {
                rect.bottom() + ROW_GAP / 2.0
            } else {
                rect.top() - ROW_GAP / 2.0
            };
            ui.painter()
                .hline(rect.x_range(), y, Stroke::new(2.0, colors.accent));
        }

        let remove_rect = Rect::from_min_max(egui::pos2(rect.right() - 30.0, rect.top()), rect.max);
        let text_rect = Rect::from_min_max(
            egui::pos2(handle_rect.right() + 2.0, rect.top()),
            egui::pos2(remove_rect.left(), rect.bottom()),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(text_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new(format!("{}.", position + 1)).color(colors.secondary));
                ui.add(
                    egui::Label::new(RichText::new(&column.label).color(colors.text))
                        .selectable(false)
                        .truncate(),
                );
            },
        );
        if !is_required(column.field) {
            let clicked = ui
                .scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_center_size(
                            remove_rect.center(),
                            egui::Vec2::splat(28.0),
                        ))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    |ui| {
                        kit::icon_button(ui, SettingsIcon::Close, &t!("export_listing.remove"))
                            .clicked()
                    },
                )
                .inner;
            if clicked {
                remove = Some(index);
            }
        }
    }

    if let Some(pointer) = pointer.filter(|_| dragging.is_some() && !released) {
        let margin = AUTO_SCROLL_MARGIN.min(viewport.height() / 2.0);
        let delta = if pointer.y < viewport.top() + margin {
            -8.0
        } else if pointer.y > viewport.bottom() - margin {
            8.0
        } else {
            0.0
        };
        if delta != 0.0 {
            ui.scroll_with_delta_animation(
                egui::vec2(0.0, -delta),
                egui::style::ScrollAnimation::none(),
            );
        }
        ui.ctx().request_repaint();
    }

    if let Some((from, slot)) = keyboard_move {
        state.options.move_exported(from, slot);
    }
    if released {
        if let Some((from, slot)) = dragging.take().zip(drop_slot) {
            state.options.move_exported(from, slot);
        }
    }
    if let Some(index) = remove {
        state.options.set_column_enabled(index, false);
    }
    ui.data_mut(|data| match dragging {
        Some(position) => {
            data.insert_temp(drag_id(), position);
        }
        None => data.remove::<usize>(drag_id()),
    });
}

/// Export position of the column being dragged.
pub(super) fn drag_id() -> egui::Id {
    egui::Id::new("folder_export_order_drag")
}

fn handle(ui: &mut egui::Ui, rect: Rect, id: egui::Id) -> egui::Response {
    let label = t!("export_listing.reorder");
    let response = ui
        .interact(rect, id, Sense::click_and_drag())
        .on_hover_text(label.as_ref());
    // egui only focuses on Tab; a click must also arm the ↑/↓ reorder keys.
    if response.clicked() || response.drag_started() {
        response.request_focus();
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label.as_ref())
    });
    let colors = theme::settings_colors(ui.ctx());
    let color = if response.hovered() || response.has_focus() {
        colors.accent
    } else {
        colors.secondary
    };
    kit::paint_icon(ui.painter(), SettingsIcon::Grip, rect.center(), 16.0, color);
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.shrink(2.0),
            4.0,
            Stroke::new(1.0, colors.accent),
            egui::StrokeKind::Inside,
        );
    }
    response
}

/// Arrow keys on a focused handle move its column instead of moving focus.
fn keyboard_offset(ui: &mut egui::Ui) -> isize {
    let (up, down) = ui.input_mut(|input| {
        (
            input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
        )
    });
    if up || down {
        // egui picks the directional focus target before widgets consume keys.
        ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    }
    down as isize - up as isize
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    #[test]
    fn clicking_the_handle_focuses_it() {
        let ctx = kit::context_with_icon_font();
        let id = egui::Id::new("clicked_handle");
        let render = |events| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(24.0, 30.0));
                    handle(ui, rect, id);
                },
            );
        };
        let click = |pressed| egui::Event::PointerButton {
            pos: pos2(20.0, 20.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        render(vec![]);
        assert_eq!(ctx.memory(|memory| memory.focused()), None);
        render(vec![
            egui::Event::PointerMoved(pos2(20.0, 20.0)),
            click(true),
        ]);
        render(vec![click(false)]);
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(id));
    }
}
