//! Review controls. Only the middle panes scroll; the footer always refers
//! to the entire selection, regardless of the category being inspected.

use super::cleanup_review_list::{render_list, ListActions};
use super::copy_progress_panel::presentation;
use super::settings_ui::interaction::clicked_inside;
use super::settings_ui::{self, SettingsIcon};
use crate::app::cleanup_state::{CleanupAge, CleanupState};
use crate::app::state::ImageViewerApp;
use crate::domain::cleanup::CleanupDeleteMode;
use crate::infrastructure::windows::formatting::format_size;
use crate::ui::fonts::layout::row_height;
use crate::ui::theme;
use eframe::egui::{self, vec2, Rect, RichText, Ui, UiBuilder};
use rust_i18n::t;

#[derive(Default)]
pub(super) struct ReviewActions {
    pub close: bool,
    pub confirm: bool,
    pub mode: Option<CleanupDeleteMode>,
    pub rescan_age: Option<CleanupAge>,
    pub list: ListActions,
}

impl ReviewActions {
    pub fn apply(self, app: &mut ImageViewerApp) {
        if let Some(age) = self.rescan_age {
            app.set_cleanup_age(age);
        } else if let Some(mode) = self.mode {
            app.set_cleanup_delete_mode(mode);
        } else if self.confirm {
            app.confirm_cleanup();
        } else {
            self.list.apply(&mut app.cleanup_state);
        }
    }
}

pub(super) fn selected_items(count: usize) -> String {
    if count == 1 {
        t!("cleanup.selected_one").into_owned()
    } else {
        t!("preview.items_selected", count = count).into_owned()
    }
}

pub(super) fn review_ui(ui: &mut Ui, state: &CleanupState, compact: bool) -> ReviewActions {
    let mut actions = ReviewActions::default();
    let area = ui.available_rect_before_wrap();
    let padding = if compact { 8.0 } else { 16.0 };
    let gap = if compact { 6.0 } else { 12.0 };
    let footer_height = summary_height(ui) + if compact { 12.0 } else { 30.0 };
    let (body, footer) = area.split_top_bottom_at_y(area.bottom() - footer_height);
    let body = body.shrink2(vec2(padding, 0.0));
    let mode_height = mode_text_height(ui) + if compact { 10.0 } else { 20.0 };
    let (panes, mode) = body
        .with_max_y(body.bottom() - gap)
        .split_top_bottom_at_y(body.bottom() - gap - mode_height);
    // Keep scroll positions when resizing moves the panes into the fitted area.
    let mut main = ui.new_child(
        UiBuilder::new()
            .id(egui::Id::new("cleanup_review_panes"))
            .max_rect(panes.with_max_y(panes.bottom() - gap)),
    );
    actions.rescan_age = age_filter(&mut main, state.age_filter(), compact);
    if state.scan_truncated {
        main.add_space(4.0);
        main.label(
            RichText::new(t!("cleanup.truncated_note"))
                .size(12.0)
                .color(theme::settings_colors(ui.ctx()).warning),
        );
    }
    main.add_space(gap);
    render_list(&mut main, state, gap, &mut actions.list);
    actions.mode = delete_mode(ui, mode, state.delete_mode);
    render_footer(ui, footer, padding, state, &mut actions);
    actions
}

fn age_filter(ui: &mut Ui, age: CleanupAge, compact: bool) -> Option<CleanupAge> {
    let labels = CleanupAge::ALL.map(|choice| match choice {
        CleanupAge::Any => t!("cleanup.age_any"),
        CleanupAge::Day => t!("cleanup.age_24h"),
        CleanupAge::Week => t!("cleanup.age_7d"),
    });
    let selected = CleanupAge::ALL.iter().position(|&choice| choice == age);
    let colors = theme::settings_colors(ui.ctx());
    let (hint, hint_color) = if age == CleanupAge::Any {
        (t!("cleanup.age_any_label"), colors.warning)
    } else {
        (t!("cleanup.age_filter_label"), colors.secondary)
    };
    settings_ui::row_frame(ui.ctx())
        .inner_margin(egui::Margin::symmetric(12, if compact { 5 } else { 9 }))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::Sides::new()
                .height(settings_ui::SEGMENTED_CHOICE_HEIGHT)
                .shrink_left()
                .show(
                    ui,
                    |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add(
                                egui::Label::new(
                                    RichText::new(t!("cleanup.age_filter_title"))
                                        .size(14.0)
                                        .strong()
                                        .color(colors.text),
                                )
                                .wrap(),
                            );
                            ui.add(
                                egui::Label::new(RichText::new(hint).size(12.5).color(hint_color))
                                    .wrap(),
                            );
                        });
                    },
                    |ui| {
                        settings_ui::segmented_choice_by_content(
                            ui,
                            &labels.each_ref().map(|label| label.as_ref()),
                            selected.unwrap_or(usize::MAX),
                        )
                    },
                )
                .1
        })
        .inner
        .map(|index| CleanupAge::ALL[index])
}

fn mode_text_height(ui: &Ui) -> f32 {
    row_height(ui, 18.0, 14.0, 0.0) + 2.0 + row_height(ui, 18.0, 12.5, 0.0)
}

fn summary_height(ui: &Ui) -> f32 {
    row_height(ui, 26.0, 21.0, 0.0) + row_height(ui, 16.0, 12.5, 0.0)
}

fn delete_mode(ui: &mut Ui, rect: Rect, mode: CleanupDeleteMode) -> Option<CleanupDeleteMode> {
    let colors = theme::settings_colors(ui.ctx());
    ui.painter().rect(
        rect,
        9,
        colors.card,
        (1.0, colors.card_border),
        egui::StrokeKind::Inside,
    );
    let margin = vec2(12.0, (rect.height() - mode_text_height(ui)) / 2.0);
    let mut row = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(margin)));
    settings_ui::use_card_control_colors(&mut row, &colors);
    row.spacing_mut().interact_size.y = 18.0;
    row.spacing_mut().item_spacing.y = 2.0;
    let mut recycle = mode == CleanupDeleteMode::RecycleBin;
    super::cleanup_modal_frame::checkbox_style(&mut row, recycle);
    let toggle = row.checkbox(
        &mut recycle,
        RichText::new(t!("cleanup.recycle_toggle"))
            .size(14.0)
            .strong()
            .color(colors.text),
    );
    let changed = clicked_inside(&toggle);
    row.horizontal(|ui| {
        let (icon, _) = ui.allocate_exact_size(egui::Vec2::splat(15.0), egui::Sense::hover());
        let (note, color) = if recycle {
            (t!("cleanup.recycle_bin_note"), colors.secondary)
        } else {
            settings_ui::paint_icon(
                ui.painter(),
                SettingsIcon::Warning,
                icon.center(),
                15.0,
                colors.warning,
            );
            (t!("cleanup.permanent_note"), colors.warning)
        };
        ui.add(egui::Label::new(RichText::new(note).size(12.5).color(color)).truncate());
    });
    changed.then_some(if recycle {
        CleanupDeleteMode::RecycleBin
    } else {
        CleanupDeleteMode::Permanent
    })
}

fn render_footer(
    ui: &mut Ui,
    rect: Rect,
    padding: f32,
    state: &CleanupState,
    actions: &mut ReviewActions,
) {
    let colors = theme::settings_colors(ui.ctx());
    ui.painter().rect_filled(
        rect,
        egui::CornerRadius {
            sw: 11,
            se: 11,
            ..Default::default()
        },
        colors.card,
    );
    ui.painter()
        .hline(rect.x_range(), rect.top(), (1.0, colors.card_border));
    let count = state.selection.selected_count();
    let size = format_size(state.selection.selected_bytes());
    let permanent = actions.mode.unwrap_or(state.delete_mode) == CleanupDeleteMode::Permanent;
    let mut row = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(vec2(padding, 0.0)))
            .id_salt("footer"),
    );
    settings_ui::use_card_control_colors(&mut row, &colors);
    egui::Sides::new()
        .height(rect.height())
        .shrink_left()
        .truncate()
        .show(
            &mut row,
            |ui| {
                ui.vertical(|ui| {
                    ui.add_space((rect.height() - summary_height(ui)) * 0.5);
                    ui.add(
                        egui::Label::new(
                            RichText::new(size).size(21.0).strong().color(colors.text),
                        )
                        .truncate(),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(selected_items(count))
                                .size(12.5)
                                .color(colors.secondary),
                        )
                        .truncate(),
                    );
                });
            },
            |ui| {
                ui.spacing_mut().button_padding.x = 14.0;
                ui.spacing_mut().interact_size.y = 36.0;
                actions.confirm =
                    confirm_button(ui, state, permanent, actions.list.changes_selection());
                let cancel = ui.add(egui::Button::new(t!("cleanup.cancel")).corner_radius(6));
                actions.close = clicked_inside(&cancel);
            },
        );
}

fn confirm_button(ui: &mut Ui, state: &CleanupState, permanent: bool, changing: bool) -> bool {
    let label = if permanent {
        t!("delete_engine.confirm_permanent")
    } else {
        t!("cleanup.clean_button")
    };
    let (fill, text) = presentation::action_colors(ui, permanent);
    // egui delivers a release to the widget that received the press. Invalidate
    // that press even if a selection edit leaves the same totals on screen.
    let count = state.selection.selected_count();
    let key = (state.current_scan_generation(), permanent, count, changing);
    ui.push_id(key, |ui| {
        if count == 0 {
            ui.disable();
        }
        let id = ui.id().with("delete_icon");
        let icon = egui::Atom::custom(id, egui::Vec2::splat(16.0));
        let button = egui::Button::new((icon, RichText::new(label).strong().color(text)))
            .gap(6.0)
            .fill(fill)
            .corner_radius(6)
            .stroke(egui::Stroke::NONE)
            .atom_ui(ui);
        if let Some(rect) = button.rect(id) {
            settings_ui::paint_icon(
                ui.painter(),
                SettingsIcon::Delete,
                rect.center(),
                16.0,
                text,
            );
        }
        if button.response.has_focus() || button.response.hovered() {
            settings_ui::paint_focus_outline(ui, button.response.rect, 6.0);
        }
        let clicked = clicked_inside(&button.response);
        !changing && presentation::decision_clicked(ui, &button.response) && clicked
    })
    .inner
}
