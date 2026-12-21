//! Search box of the toolbar and the results list under it: keyboard
//! navigation, activation and dismissal.

use super::{activate_result, SEARCH_TEXT_EDIT_ID};
use crate::app::disk_analysis_state::DiskAnalysisState;
use crate::ui::components::keycaps::Keycaps;
use crate::ui::components::settings_ui::{paint_icon, SettingsIcon};
use crate::ui::disk_analysis::style::{self, CONTROL_HEIGHT};
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

const SEARCH_ICON_INSET: f32 = 34.0;

fn search_edit_id() -> egui::Id {
    egui::Id::new(SEARCH_TEXT_EDIT_ID)
}

pub(super) fn handle_search_shortcuts(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let ctrl_f = ctx.input(|i| {
        i.key_pressed(egui::Key::F) && i.modifiers.ctrl && !i.modifiers.shift && !i.modifiers.alt
    });
    if ctrl_f {
        ctx.memory_mut(|mem| mem.request_focus(search_edit_id()));
        state.search_open = !state.search_text.trim().is_empty();
    }
}

/// Framed search box: icon, borderless text edit and a Ctrl+F keycap while
/// it is empty. Returns the frame rectangle (the results popup anchors to it).
pub(super) fn render_search_field(
    state: &mut DiskAnalysisState,
    ui: &mut egui::Ui,
    width: f32,
) -> egui::Rect {
    let colors = style::colors(ui.ctx());
    let id = search_edit_id();
    let (field, container) =
        ui.allocate_exact_size(egui::vec2(width, CONTROL_HEIGHT), egui::Sense::hover());
    let frame = ui.painter().add(egui::Shape::Noop);

    let keycaps = state
        .search_text
        .is_empty()
        .then(|| Keycaps::new(ui, ["Ctrl+F"], colors.secondary))
        .filter(|keycaps| keycaps.size.x + SEARCH_ICON_INSET + 80.0 < width);
    let right_inset = keycaps.as_ref().map_or(10.0, |k| k.size.x + 16.0);
    let edit = egui::Rect::from_min_max(
        field.left_top() + egui::vec2(SEARCH_ICON_INSET, 1.0),
        field.right_bottom() - egui::vec2(right_inset, 1.0),
    );
    let hint = t!("disk_analysis.search_placeholder");
    let response = ui.put(
        edit,
        egui::TextEdit::singleline(&mut state.search_text)
            .id(id)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .hint_text(egui::RichText::new(hint.as_ref()).color(colors.secondary))
            .text_color(colors.text)
            .vertical_align(egui::Align::Center),
    );
    if response.changed() {
        state.mark_search_changed();
    }
    // Clicking back into the field shows the results a click outside hid.
    if response.clicked() && !state.search_results.is_empty() {
        state.search_open = true;
    }
    if state.search_text.trim().is_empty() {
        state.search_open = false;
    }

    let focus = response.has_focus();
    let border = if focus {
        colors.accent
    } else if container.contains_pointer() {
        colors.secondary
    } else {
        colors.card_border
    };
    ui.painter().set(
        frame,
        egui::epaint::RectShape::new(
            field,
            style::CONTROL_RADIUS,
            theme::input_bg_color(ui.ctx()),
            egui::Stroke::new(if focus { 1.5 } else { 1.0 }, border),
            egui::StrokeKind::Inside,
        ),
    );
    paint_icon(
        ui.painter(),
        SettingsIcon::Search,
        egui::pos2(field.left() + 17.0, field.center().y),
        style::ICON_SIZE,
        if focus {
            colors.accent
        } else {
            colors.secondary
        },
    );
    if let Some(keycaps) = keycaps {
        let pos = egui::pos2(
            field.right() - 8.0 - keycaps.size.x,
            field.center().y - keycaps.size.y / 2.0,
        );
        keycaps.paint(ui.painter(), pos, &colors);
    }
    // Clicking the icon inset still focuses the field.
    let icon_hit = egui::Rect::from_min_max(field.min, egui::pos2(edit.left(), field.bottom()));
    if ui
        .interact(
            icon_hit,
            id.with("icon_hit"),
            egui::Sense::click() - egui::Sense::focusable_noninteractive(),
        )
        .clicked_by(egui::PointerButton::Primary)
    {
        response.request_focus();
    }

    // Enter activates the highlighted result; arrows navigate. Down also
    // shows a list that a click outside had hidden.
    let focused = ui.ctx().memory(|mem| mem.has_focus(id));
    let reopen = focused
        && !state.search_open
        && !state.search_results.is_empty()
        && ui.input(|i| i.key_pressed(egui::Key::ArrowDown));
    if reopen {
        state.search_open = true;
        ui.ctx().request_repaint();
    } else if focused && state.search_open && !state.search_results.is_empty() {
        let (up, down, enter) = ui.ctx().input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Enter),
            )
        });
        if up {
            state.search_selected = state.search_selected.saturating_sub(1);
        }
        if down && state.search_selected + 1 < state.search_results.len() {
            state.search_selected += 1;
        }
        if up || down {
            ui.ctx().request_repaint();
        }
        if enter {
            let idx =
                state.search_results[state.search_selected.min(state.search_results.len() - 1)];
            activate_result(state, idx);
            ui.ctx().memory_mut(|mem| mem.surrender_focus(id));
        }
    }
    field
}

/// Dropdown list of search results anchored under the toolbar area.
pub(super) fn render_search_results_popup(
    state: &mut DiskAnalysisState,
    ui: &mut egui::Ui,
    search_rect: egui::Rect,
) -> Option<egui::Rect> {
    if !state.search_open || state.search_results.is_empty() {
        return None;
    }
    let model = state.model.clone()?;
    let results = state.search_results.clone();
    let row_height = 22.0;
    let visible_rows = results.len().min(10) as f32;
    let popup_height = visible_rows * row_height + 12.0;
    let popup_width = search_rect.width().clamp(360.0, 640.0);
    let mut pending_activation = None;

    let popup_response = egui::Area::new(egui::Id::new("disk_analysis_search_results"))
        .order(egui::Order::Foreground)
        .fixed_pos(search_rect.left_bottom() + egui::vec2(0.0, 4.0))
        .show(ui.ctx(), |ui: &mut egui::Ui| {
            theme::effects::popup_frame(ui).show(ui, |ui| {
                ui.set_min_size(egui::vec2(popup_width, popup_height));
                egui::ScrollArea::vertical()
                    .id_salt("disk_analysis_search_results_scroll")
                    .show_rows(ui, row_height, results.len(), |ui, range| {
                        for row in range {
                            let Some(&idx) = results.get(row) else {
                                continue;
                            };
                            let Some(node) = model.nodes.get(idx as usize) else {
                                continue;
                            };
                            let selected_row =
                                row == state.search_selected.min(results.len().saturating_sub(1));
                            let label = format!(
                                "{}  {}",
                                node.name,
                                if node.is_dir {
                                    String::new()
                                } else {
                                    format!(
                                        "({})",
                                        crate::infrastructure::windows::formatting::format_size(
                                            node.size
                                        )
                                    )
                                }
                            );
                            let mut resp = ui.allocate_response(
                                egui::vec2(ui.available_width(), row_height),
                                egui::Sense::click(),
                            );
                            ui.painter().rect_filled(
                                resp.rect,
                                3.0,
                                if selected_row {
                                    ui.visuals().selection.bg_fill
                                } else if resp.hovered() {
                                    ui.visuals().widgets.hovered.bg_fill
                                } else {
                                    egui::Color32::TRANSPARENT
                                },
                            );
                            let text_color = crate::ui::disk_analysis::analyzer_text_color(ui);
                            let font_id = egui::FontId::proportional(13.0);
                            let max_text_width = (resp.rect.width() - 12.0).max(1.0);
                            let full_galley = ui.painter().layout_no_wrap(
                                label.clone(),
                                font_id.clone(),
                                text_color,
                            );
                            let truncated = full_galley.size().x > max_text_width;
                            let galley = if truncated {
                                egui::WidgetText::from(
                                    egui::RichText::new(&label).size(13.0).color(text_color),
                                )
                                .into_galley(
                                    ui,
                                    Some(egui::TextWrapMode::Truncate),
                                    max_text_width,
                                    font_id,
                                )
                            } else {
                                full_galley
                            };
                            let text_rect = resp.rect.shrink2(egui::vec2(6.0, 0.0));
                            let text_pos = egui::pos2(
                                text_rect.left(),
                                text_rect.center().y - galley.size().y / 2.0,
                            );
                            ui.painter()
                                .with_clip_rect(text_rect)
                                .galley(text_pos, galley, text_color);
                            if truncated {
                                resp = resp.on_hover_text(node.name.clone());
                            }
                            if resp.clicked() {
                                pending_activation = Some(idx);
                            } else if resp.hovered() {
                                state.search_selected = row;
                            }
                        }
                    });
            });
        });

    if let Some(idx) = pending_activation {
        if activate_result(state, idx) {
            ui.ctx()
                .memory_mut(|mem| mem.surrender_focus(search_edit_id()));
        }
    }

    // A press anywhere else (treemap, sidebar, results panel) only hides the
    // list; the text and results stay so clicking the field shows them again.
    let press = ui.input(|i| {
        i.pointer
            .any_pressed()
            .then(|| i.pointer.press_origin())
            .flatten()
    });
    if dismisses_results(press, popup_response.response.rect, search_rect) {
        state.search_open = false;
        ui.ctx().request_repaint();
    }

    Some(popup_response.response.rect)
}

/// Whether a pointer press at `press` closes the results list: anywhere
/// except on the list itself or on the search field.
fn dismisses_results(press: Option<egui::Pos2>, list: egui::Rect, field: egui::Rect) -> bool {
    press.is_some_and(|pos| !list.contains(pos) && !field.contains(pos))
}

#[cfg(test)]
mod tests {
    use super::dismisses_results;
    use eframe::egui;

    #[test]
    fn only_presses_outside_the_list_and_the_field_close_the_results() {
        let field = egui::Rect::from_min_size(egui::pos2(100.0, 10.0), egui::vec2(300.0, 36.0));
        let list = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(400.0, 200.0));
        assert!(!dismisses_results(None, list, field));
        assert!(!dismisses_results(
            Some(egui::pos2(150.0, 100.0)),
            list,
            field
        ));
        assert!(!dismisses_results(
            Some(egui::pos2(150.0, 20.0)),
            list,
            field
        ));
        assert!(dismisses_results(
            Some(egui::pos2(600.0, 400.0)),
            list,
            field
        ));
        assert!(dismisses_results(Some(egui::pos2(20.0, 20.0)), list, field));
    }
}
