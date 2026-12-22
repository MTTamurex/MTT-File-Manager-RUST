//! A comparison window. Filesystem work belongs to background workers,
//! never to these widgets.
use super::*;
use crate::app::disk_analysis_duplicates::{DuplicateGroup, DuplicateReview};
use egui::{vec2, Align, Frame, Layout, Margin, RichText, Stroke};

mod layout;
mod matrix;

#[cfg(test)]
mod tests;

fn comparison_window(ctx: &egui::Context, opening: bool) -> egui::Window<'static> {
    let id = egui::Id::new("duplicate_comparison_window");
    let center = ctx.viewport_rect().center();
    let colors = style::colors(ctx);
    let available = (ctx.content_rect().size() - vec2(16.0, 16.0)).max(egui::Vec2::splat(1.0));
    let window = egui::Window::new(t!("disk_analysis.dup_compare").to_string())
        .id(id)
        .title_bar(false)
        .collapsible(false)
        .frame(
            Frame::window(&ctx.global_style())
                .fill(crate::ui::theme::effects::overlay(ctx, colors.content))
                .inner_margin(Margin::ZERO)
                .corner_radius(10)
                .stroke(Stroke::new(1.0, colors.card_border)),
        )
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(center)
        .default_size(vec2(920.0, 680.0).min(available))
        .min_size(vec2(340.0, 180.0).min(available))
        .max_size(available)
        .resizable(true);
    if opening {
        // Only on opening: prevent egui's drag state from restoring the
        // previous position over current_pos. Later frames remain movable.
        window.movable(false).current_pos(center)
    } else {
        window
    }
}

pub(super) fn render(
    state: &mut DiskAnalysisState,
    parent: &mut egui::Ui,
    model: &Arc<DiskAnalysisModel>,
    report: &Arc<DuplicateReport>,
    requested_group: Option<usize>,
) {
    let opening =
        requested_group.is_some_and(|idx| state.duplicates.review.open_group(report, idx));
    let Some(group_idx) = state.duplicates.review.active_group else {
        return;
    };
    let Some(group) = report.groups.get(group_idx) else {
        state.duplicates.review.close();
        return;
    };
    state.duplicates.review.queue_visible(model);
    let mut open = true;
    let style = parent.style().clone();
    comparison_window(parent.ctx(), opening)
        .open(&mut open)
        .show(parent.ctx(), |ui| {
            ui.set_style(style);
            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
            header(ui, &mut state.duplicates.review, group.members.len());
            divider(ui);
            // After a removal the worker can reopen the surviving group
            // without a Compare click. Show the new pair before its actions.
            let pair = state
                .duplicates
                .review
                .entries
                .each_ref()
                .map(|entry| entry.as_ref().map(|entry| entry.idx));
            let id = ui.make_persistent_id("duplicate_comparison_pair");
            let changed = ui.data_mut(|data| {
                let previous = data.get_temp_mut_or_default(id);
                std::mem::replace(previous, pair) != pair
            });
            let action = layout::body(ui, group.has_hardlinks, opening || changed, |ui| {
                matrix::render(
                    ui,
                    &mut state.duplicates.review,
                    state.duplicates.deletion.is_open(),
                    report,
                    model,
                    opening,
                )
            });
            match action {
                Some(matrix::Action::Open(path)) => {
                    crate::disk_analyzer::open_in_main::open_path_in_main_app(&path, false);
                }
                Some(matrix::Action::CopyPath(path)) => {
                    let _ = crate::application::file_operations::copy_path_to_clipboard(
                        std::path::Path::new(&path),
                    );
                }
                Some(matrix::Action::Delete(idx)) => {
                    state.duplicates.deletion.start(
                        report,
                        &state.duplicates.review,
                        model,
                        idx,
                        state.viewport_hwnd.unwrap_or(0),
                    );
                }
                None => {}
            }
        });
    if !open {
        state.duplicates.review.close();
    }
    if state.duplicates.review.is_pending() {
        parent
            .ctx()
            .request_repaint_after(std::time::Duration::from_millis(50));
    }
}

fn divider(ui: &mut egui::Ui) {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 1.0));
    style::hline(ui.painter(), rect.x_range(), rect.center().y, ui.ctx());
}

fn header(ui: &mut egui::Ui, review: &mut DuplicateReview, count: usize) {
    let colors = style::colors(ui.ctx());
    let refresh = t!("disk_analysis.dup_review_refresh");
    let button = ActionButton::new(&refresh)
        .icon(SettingsIcon::Refresh)
        .compact();
    Frame::new()
        .fill(colors.card)
        .corner_radius(egui::CornerRadius {
            nw: 9,
            ne: 9,
            ..Default::default()
        })
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let button_width = button.width(ui);
                let compact = ui.available_width() < button_width + 366.0;
                let actions_width = if compact { 28.0 } else { button_width } + 44.0;
                settings_ui::icon_tile(ui, SettingsIcon::DualPanel);
                let title_width = (ui.available_width() - actions_width).max(1.0);
                ui.allocate_ui_with_layout(
                    vec2(title_width, style::CONTROL_HEIGHT),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(title_width);
                        ui.add(
                            egui::Label::new(
                                RichText::new(t!("disk_analysis.dup_compare"))
                                    .size(style::TITLE_SIZE)
                                    .strong()
                                    .color(colors.text),
                            )
                            .wrap(),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(t!("disk_analysis.dup_review_count", count = count))
                                    .size(style::CAPTION_SIZE + 0.5)
                                    .color(colors.secondary),
                            )
                            .wrap(),
                        );
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let close = settings_ui::icon_button(
                        ui,
                        SettingsIcon::Close,
                        &t!("disk_analysis.dup_delete_close"),
                    );
                    if activated(&close) {
                        ui.close_kind(egui::UiKind::Window);
                    }
                    let response = if compact {
                        settings_ui::icon_button(ui, SettingsIcon::Refresh, &refresh)
                    } else {
                        button.show(ui)
                    };
                    if activated(&response) {
                        review.refresh();
                    }
                });
            });
        });
}

fn notice(
    ui: &mut egui::Ui,
    icon: SettingsIcon,
    color: egui::Color32,
    text: impl Into<egui::WidgetText>,
) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        style::inline_icon(ui, icon, style::ICON_SIZE, color);
        ui.add(egui::Label::new(text).wrap());
    });
}

fn selector(
    ui: &mut egui::Ui,
    review: &mut DuplicateReview,
    slot: usize,
    group: &DuplicateGroup,
    model: &DiskAnalysisModel,
    focus: bool,
) {
    let Some(entry) = &review.entries[slot] else {
        return;
    };
    let idx = entry.idx;
    let Ok(position) = group.members.binary_search_by_key(&idx, |m| m.idx) else {
        return;
    };
    let mut selected = idx;
    style::use_compact_controls(ui);
    ui.spacing_mut().button_padding = vec2(8.0, 5.0);
    let title = t!(
        "disk_analysis.dup_review_copy_number",
        number = position + 1,
        total = group.members.len()
    );
    let salt = ("duplicate_review_copy", slot);
    let id = ui.make_persistent_id(egui::IdSalt::new(salt));
    let was_open = egui::ComboBox::is_open(ui.ctx(), id);
    let response = egui::ComboBox::from_id_salt(salt)
        .popup_style(crate::ui::theme::stable_menu_rows.into())
        .selected_text(RichText::new(title.as_ref()).strong())
        .width(ui.available_width())
        .truncate()
        .show_ui(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            ui.spacing_mut().interact_size.y = ROW_HEIGHT;
            ui.spacing_mut().button_padding.y = 2.0;
            const HEIGHT: f32 = 200.0;
            let mut list = egui::ScrollArea::vertical().max_height(HEIGHT);
            if !was_open {
                // Reopen on this slot's selection, even after a swap or a different group.
                let gap = ui.spacing().item_spacing.y;
                let stride = ROW_HEIGHT + gap;
                let end = (stride * group.members.len() as f32 - gap - HEIGHT).max(0.0);
                let center = position as f32 * stride + ROW_HEIGHT * 0.5;
                list = list.vertical_scroll_offset((center - HEIGHT * 0.5).clamp(0.0, end));
            }
            list.show_rows(ui, ROW_HEIGHT, group.members.len(), |ui, range| {
                for position in range {
                    let member = &group.members[position];
                    let label = format!(
                        "{} · {}",
                        position + 1,
                        model.nodes[member.idx as usize].name
                    );
                    let option = ui
                        .selectable_label(selected == member.idx, label)
                        .on_hover_ui(|ui| {
                            ui.label(model.path_of(member.idx));
                        });
                    if option_chosen(ui, &option, id) {
                        selected = member.idx;
                    }
                }
            });
        })
        .response
        .on_hover_text(title.as_ref());
    if focus {
        response.request_focus();
    }
    reveal_focus(&response);
    if selected != idx && review.select_copy(slot, selected) {
        // Both selector labels may already be painted with the previous pair.
        ui.ctx()
            .request_discard("duplicate comparison selection changed");
    }
}
