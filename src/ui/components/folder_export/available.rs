//! Middle panel: every exportable column, grouped and searchable. Checking a
//! column adds it to the export order; this panel never reorders columns.
use super::chrome::{self, CONTROL_RADIUS, SECONDARY_SIZE};
use super::*;
use crate::domain::list_columns::ColumnId;
use crate::ui::components::settings_ui::{self as kit, SettingsIcon, StatusVisual, Tone};
use crate::ui::theme;
use egui::RichText;

/// Remembers whether the search field had focus, so Escape can leave the
/// field without closing the dialog.
pub(super) fn search_focus_id() -> egui::Id {
    egui::Id::new("folder_export_column_search_focused")
}

pub(super) fn render(ui: &mut egui::Ui, state: &mut FolderExportState) {
    let query = state.column_query.trim().to_lowercase();
    let columns = &state.options.columns;
    let visible: Vec<usize> = (0..columns.len())
        .filter(|&index| query.is_empty() || columns[index].label.to_lowercase().contains(&query))
        .collect();

    let mut bulk = None;
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let (none, all) = if query.is_empty() {
                (
                    t!("export_listing.clear_all"),
                    t!("export_listing.select_all"),
                )
            } else {
                (
                    t!("export_listing.clear_shown"),
                    t!("export_listing.select_shown"),
                )
            };
            if kit::icon_button(ui, SettingsIcon::SelectNone, &none).clicked() {
                bulk = Some(false);
            }
            if kit::icon_button(ui, SettingsIcon::SelectAll, &all).clicked() {
                bulk = Some(true);
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                chrome::panel_title(ui, &t!("export_listing.available"));
            });
        });
    });
    ui.add_space(4.0);
    search_field(ui, &mut state.column_query);
    ui.add_space(6.0);

    // Enabling moves a column to the end, so bulk targets are kept by identity,
    // in the order they are shown, before anything changes.
    let mut shown = visible.clone();
    shown.sort_by_cached_key(|&index| display_key(&state.options.columns[index]));
    let shown: Vec<_> = shown
        .into_iter()
        .map(|index| state.options.columns[index].field)
        .collect();
    let toggled = list(ui, &state.options.columns, &visible, !query.is_empty());
    if let Some((index, enabled)) = toggled {
        state.options.set_column_enabled(index, enabled);
    }
    if let Some(enabled) = bulk {
        for field in shown {
            if let Some(index) = state
                .options
                .columns
                .iter()
                .position(|column| column.field == field)
            {
                state.options.set_column_enabled(index, enabled);
            }
        }
    }
}

fn search_field(ui: &mut egui::Ui, query: &mut String) {
    let colors = theme::settings_colors(ui.ctx());
    egui::Frame::new()
        .fill(theme::input_bg_color(ui.ctx()))
        .stroke(egui::Stroke::new(1.0, colors.card_border))
        .corner_radius(CONTROL_RADIUS)
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (rect, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::hover());
                kit::paint_icon(
                    ui.painter(),
                    SettingsIcon::Search,
                    rect.center(),
                    15.0,
                    colors.secondary,
                );
                let clear_width = if query.is_empty() { 0.0 } else { 24.0 };
                let edit = ui.add(
                    egui::TextEdit::singleline(query)
                        .id_salt("export_column_search")
                        .frame(egui::Frame::NONE)
                        .hint_text(t!("export_listing.find_column"))
                        .desired_width((ui.available_width() - clear_width).max(40.0)),
                );
                let focused = edit.has_focus();
                ui.ctx()
                    .data_mut(|data| data.insert_temp(search_focus_id(), focused));
                if !query.is_empty() && clear_button(ui).clicked() {
                    query.clear();
                    edit.request_focus();
                }
            });
        });
}

fn clear_button(ui: &mut egui::Ui) -> egui::Response {
    let label = t!("export_listing.clear_search");
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(18.0), egui::Sense::click());
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label.as_ref());
    let colors = theme::settings_colors(ui.ctx());
    let active = response.hovered() || response.has_focus();
    if active {
        ui.painter().rect_filled(rect, 4.0, colors.control_hover);
    }
    let color = if active {
        colors.accent
    } else {
        colors.secondary
    };
    kit::paint_icon(
        ui.painter(),
        SettingsIcon::Close,
        rect.center(),
        13.0,
        color,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label.as_ref())
    });
    response
}

/// Position in the picker: by group, then as within the group.
fn display_key(column: &ExportColumn) -> (usize, u8, String) {
    let group = ColumnGroup::ALL
        .iter()
        .position(|group| *group == column.group)
        .unwrap_or(usize::MAX);
    let (rank, label) = sort_key(column);
    (group, rank, label)
}

/// Built-in columns first in a familiar order, then properties by name.
fn sort_key(column: &ExportColumn) -> (u8, String) {
    let rank = match column.field {
        Field::Column(ColumnId::Name) => 0,
        Field::Column(ColumnId::Type) => 1,
        Field::Column(ColumnId::Size) => 2,
        Field::Column(ColumnId::Date) => 3,
        Field::Column(ColumnId::Status) => 4,
        Field::RelativePath => 5,
        Field::Column(ColumnId::Tags) => 6,
        _ => 7,
    };
    (rank, column.label.to_lowercase())
}

fn group_label(group: ColumnGroup) -> std::borrow::Cow<'static, str> {
    match group {
        ColumnGroup::General => t!("export_listing.group_general"),
        ColumnGroup::Paths => t!("export_listing.group_paths"),
        ColumnGroup::Dates => t!("export_listing.group_dates"),
        ColumnGroup::Image => t!("export_listing.group_image"),
        ColumnGroup::Video => t!("export_listing.group_video"),
        ColumnGroup::Audio => t!("export_listing.group_audio"),
        ColumnGroup::Media => t!("export_listing.group_media"),
        ColumnGroup::Document => t!("export_listing.group_document"),
        ColumnGroup::Email => t!("export_listing.group_email"),
        ColumnGroup::TagsAttributes => t!("export_listing.group_tags"),
        ColumnGroup::Other => t!("export_listing.group_other"),
    }
}

/// Returns the column whose checkbox was toggled, with its new state.
fn list(
    ui: &mut egui::Ui,
    columns: &[ExportColumn],
    visible: &[usize],
    searching: bool,
) -> Option<(usize, bool)> {
    let colors = theme::settings_colors(ui.ctx());
    ui.visuals_mut().extreme_bg_color = colors.content;
    let mut toggled = None;
    egui::ScrollArea::vertical()
        .id_salt("export_available_columns")
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            ui.set_width(ui.available_width() - 4.0);
            if visible.is_empty() {
                ui.add_space(24.0);
                kit::status_message(
                    ui,
                    StatusVisual::Icon(SettingsIcon::Search),
                    Tone::Muted,
                    &t!("export_listing.no_match"),
                    &t!("export_listing.no_match_hint"),
                );
                return;
            }
            for group in ColumnGroup::ALL {
                let mut members: Vec<usize> = visible
                    .iter()
                    .copied()
                    .filter(|&index| columns[index].group == group)
                    .collect();
                if members.is_empty() {
                    continue;
                }
                members.sort_by_cached_key(|&index| sort_key(&columns[index]));
                let checked = members
                    .iter()
                    .filter(|&&index| columns[index].enabled)
                    .count();
                let header = |ui: &mut egui::Ui| {
                    ui.label(
                        RichText::new(group_label(group))
                            .strong()
                            .color(colors.accent),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{checked}/{}", members.len()))
                                .size(SECONDARY_SIZE)
                                .color(colors.secondary),
                        );
                    });
                };
                let mut rows = |ui: &mut egui::Ui| {
                    for &index in &members {
                        if let Some(enabled) = row(ui, &columns[index]) {
                            toggled = Some((index, enabled));
                        }
                    }
                };
                if searching {
                    // Matches stay reachable even inside a collapsed group.
                    ui.horizontal(header);
                    rows(ui);
                } else {
                    let id = ui.make_persistent_id(("export_column_group", group as u8));
                    egui::collapsing_header::CollapsingState::load_with_default_open(
                        ui.ctx(),
                        id,
                        true,
                    )
                    .show_header(ui, header)
                    .body(rows);
                }
                ui.add_space(4.0);
            }
        });
    toggled
}

fn row(ui: &mut egui::Ui, column: &ExportColumn) -> Option<bool> {
    let required = is_required(column.field);
    let mut enabled = column.enabled;
    let response = ui
        .add_enabled_ui(!required, |ui| {
            ui.add(egui::Checkbox::new(&mut enabled, &column.label))
        })
        .inner;
    let response = if required {
        response.on_disabled_hover_text(t!("export_listing.required"))
    } else {
        response
    };
    response.changed().then_some(enabled)
}
