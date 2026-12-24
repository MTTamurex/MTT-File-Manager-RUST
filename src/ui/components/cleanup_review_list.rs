//! The two review panes share selection data, but only category navigation
//! changes which contiguous slice of candidates is shown in the file pane.

mod files;

use super::cleanup_modal_frame::SCROLLBAR_GUTTER;
use super::settings_ui::interaction::clicked_inside;
use super::settings_ui::{self, SettingsIcon};
use crate::app::cleanup_selection::{CategoryGroup, CategorySelection, CleanupColumn};
use crate::app::cleanup_state::CleanupState;
use crate::domain::cleanup::CleanupCategoryId;
use crate::infrastructure::windows::formatting::format_size;
use crate::ui::theme;
use eframe::egui::{self, pos2, vec2, Align, Layout, Rect, RichText, Sense, Ui, UiBuilder};
use rust_i18n::t;

#[derive(Default)]
pub(super) struct ListActions {
    activate: Option<CleanupCategoryId>,
    sort: Option<(CleanupCategoryId, CleanupColumn)>,
    set_category: Option<(CleanupCategoryId, bool)>,
    set_item: Option<(usize, bool)>,
}

impl ListActions {
    pub fn changes_selection(&self) -> bool {
        self.set_item.is_some() || self.set_category.is_some()
    }

    pub fn apply(self, state: &mut CleanupState) {
        if let Some(category) = self.activate {
            state.active_category = Some(category);
        }
        if let Some((category, column)) = self.sort {
            state.selection.sort_category(category, column);
        }
        if let Some((category, selected)) = self.set_category {
            state.selection.set_category_selected(category, selected);
        }
        if let Some((index, selected)) = self.set_item {
            state.selection.set_selected(index, selected);
        }
    }
}

pub(super) fn category_info(category: CleanupCategoryId) -> (SettingsIcon, String) {
    use CleanupCategoryId::*;
    let (icon, label) = match category {
        UserTemp => (SettingsIcon::Folder, t!("cleanup.category.user_temp")),
        SystemTemp => (SettingsIcon::Display, t!("cleanup.category.system_temp")),
        DirectXShaderCache => (
            SettingsIcon::Layers,
            t!("cleanup.category.directx_shader_cache"),
        ),
        ErrorReports => (SettingsIcon::Document, t!("cleanup.category.error_reports")),
        CrashDumps => (SettingsIcon::Warning, t!("cleanup.category.crash_dumps")),
        ExplorerThumbnailCache => (
            SettingsIcon::Image,
            t!("cleanup.category.explorer_thumbnail_cache"),
        ),
        DevelopmentCaches => (
            SettingsIcon::Code,
            t!("cleanup.category.development_caches"),
        ),
        GpuShaderCache => (SettingsIcon::Cpu, t!("cleanup.category.gpu_shader_cache")),
        UserErrorReports => (
            SettingsIcon::Message,
            t!("cleanup.category.user_error_reports"),
        ),
        WindowsMinidumps => (
            SettingsIcon::Activity,
            t!("cleanup.category.windows_minidumps"),
        ),
    };
    (icon, label.into_owned())
}

pub(super) fn category_description(category: CleanupCategoryId) -> std::borrow::Cow<'static, str> {
    use CleanupCategoryId::*;
    match category {
        UserTemp => t!("cleanup.description.user_temp"),
        SystemTemp => t!("cleanup.description.system_temp"),
        DirectXShaderCache => t!("cleanup.description.directx_shader_cache"),
        ErrorReports => t!("cleanup.description.error_reports"),
        CrashDumps => t!("cleanup.description.crash_dumps"),
        ExplorerThumbnailCache => t!("cleanup.description.explorer_thumbnail_cache"),
        DevelopmentCaches => t!("cleanup.description.development_caches"),
        GpuShaderCache => t!("cleanup.description.gpu_shader_cache"),
        UserErrorReports => t!("cleanup.description.user_error_reports"),
        WindowsMinidumps => t!("cleanup.description.windows_minidumps"),
    }
}

/// The selection model contains only nonempty ranges. Empty rows are
/// presentation-only and never add candidates to the selection.
fn group_for(state: &CleanupState, category: CleanupCategoryId) -> CategoryGroup {
    state
        .selection
        .groups()
        .iter()
        .find(|group| group.category == category)
        .cloned()
        .unwrap_or(CategoryGroup {
            category,
            range: 0..0,
            total_bytes: 0,
            selected_count: 0,
            selected_bytes: 0,
            sort: Default::default(),
        })
}

pub(super) fn render_list(ui: &mut Ui, state: &CleanupState, gap: f32, actions: &mut ListActions) {
    let area = ui.available_rect_before_wrap();
    let split = area.left() + (area.width() - gap) * 0.38;
    let left = area.with_max_x(split);
    let right = area.with_min_x(split + gap);
    let selected = state
        .selection
        .groups()
        .iter()
        .filter(|g| g.selected_count > 0)
        .count();
    let counter = format!("{selected} / {}", state.review_categories.len());
    let mut categories = pane(ui, left, &t!("cleanup.categories"), Some(&counter));
    let count = state.review_categories.len().max(1);
    let height = ((categories.available_height() - 10.0) / count as f32)
        .floor()
        .clamp(50.0, 72.0);
    let generation = state.current_scan_generation();
    let reveal_id = categories.make_persistent_id("cleanup_revealed_category");
    let size = categories.available_size();
    let reveal = categories.data_mut(|data| {
        let key = (generation, state.active_category, size);
        if data.get_temp(reveal_id) == Some(key) {
            return false;
        }
        data.insert_temp(reveal_id, key);
        true
    });
    scroll_area(("categories", generation)).show(&mut categories, |ui| {
        ui.add_space(5.0);
        for &category in &state.review_categories {
            let group = group_for(state, category);
            let active = state.active_category == Some(category);
            let row = category_row(ui, &group, active, height, actions);
            if (reveal && active) || row.gained_focus() {
                row.scroll_to_me(None);
            }
        }
        ui.add_space(5.0);
    });

    if let Some(category) = state.active_category {
        let group = group_for(state, category);
        let mut files = pane(ui, right, &category_info(category).1, None);
        files::show(&mut files, state, &group, actions);
    } else {
        ui.place(right, egui::Label::new(t!("cleanup.no_candidates")).wrap());
    }
}

fn pane(ui: &mut Ui, rect: Rect, title: &str, counter: Option<&str>) -> Ui {
    let colors = theme::settings_colors(ui.ctx());
    ui.painter().rect(
        rect,
        9,
        colors.content,
        (1.0, colors.card_border),
        egui::StrokeKind::Inside,
    );
    let rect = rect.shrink(1.0);
    let height = if rect.height() < 260.0 { 32.0 } else { 40.0 };
    let (heading, body) = rect.split_top_bottom_at_y(rect.top() + height);
    let mut row = ui.new_child(UiBuilder::new().max_rect(heading.shrink2(vec2(12.0, 0.0))));
    egui::Sides::new()
        .height(height)
        .shrink_left()
        .truncate()
        .show(
            &mut row,
            |ui| {
                ui.add(
                    egui::Label::new(RichText::new(title).size(14.5).strong().color(colors.text))
                        .truncate(),
                );
            },
            |ui| {
                if let Some(text) = counter {
                    ui.label(RichText::new(text).size(12.5).color(colors.secondary));
                }
            },
        );
    ui.painter()
        .hline(rect.x_range(), heading.bottom(), (1.0, colors.card_border));
    let mut pane = ui.new_child(UiBuilder::new().max_rect(body));
    pane.shrink_clip_rect(body);
    pane.spacing_mut().item_spacing.y = 0.0;
    pane.spacing_mut().interact_size.y = 18.0;
    pane.style_mut().animation_time = 0.0;
    pane
}

fn scroll_area(id: impl std::hash::Hash + std::fmt::Debug) -> egui::ScrollArea {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .animated(false)
        .auto_shrink([false, false])
        .min_scrolled_height(0.0)
}

fn group_checkbox(ui: &mut Ui, rect: Rect, group: &CategoryGroup, actions: &mut ListActions) {
    let selection = group.selection();
    let mut checked = selection == CategorySelection::All;
    let mut cell = ui.new_child(
        UiBuilder::new()
            .id_salt(group.category)
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    super::cleanup_modal_frame::checkbox_style(&mut cell, selection != CategorySelection::None);
    let checkbox = egui::Checkbox::without_text(&mut checked)
        .indeterminate(selection == CategorySelection::Partial);
    // Clipping alone does not prevent egui from activating a focused checkbox.
    let visible = ui.clip_rect().intersect(rect).is_positive();
    let response = cell.add_enabled(visible && group.item_count() != 0, checkbox);
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_label(format!(
            "{}: {}",
            t!("status_bar.select_all"),
            category_info(group.category).1
        ));
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if clicked_inside(&response) {
        // An indeterminate checkbox, like an unchecked one, selects all.
        actions.set_category = Some((group.category, checked));
    }
}

fn category_summary(group: &CategoryGroup) -> String {
    let count = group.item_count();
    let all = group.selected_count == count;
    let items = if count == 1 {
        let one = t!("status_bar.item_one");
        if all {
            one.into_owned()
        } else {
            format!("0 / {one}")
        }
    } else {
        let count = if all {
            count.to_string()
        } else {
            format!("{} / {count}", group.selected_count)
        };
        t!("status_bar.item_many", count = count).into_owned()
    };
    let total = format_size(group.total_bytes);
    if all {
        return format!("{items} · {total}");
    }
    let selected = format_size(group.selected_bytes);
    // Suppress the first unit only when both sizes use the same one.
    let first = match (selected.rsplit_once(' '), total.rsplit_once(' ')) {
        (Some((number, a)), Some((_, b))) if a == b => number,
        _ => &selected,
    };
    format!("{items} · {first} / {total}")
}

fn category_row(
    ui: &mut Ui,
    group: &CategoryGroup,
    active: bool,
    min_height: f32,
    actions: &mut ListActions,
) -> egui::Response {
    let colors = theme::settings_colors(ui.ctx());
    let (icon, title) = category_info(group.category);
    let summary = category_summary(group);
    let width = (ui.available_width() - SCROLLBAR_GUTTER).max(1.0);
    let text_width = (width - 84.0).max(1.0);
    let name = egui::WidgetText::from(RichText::new(&title).size(13.5).strong().color(colors.text))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Wrap),
            text_width,
            egui::TextStyle::Body,
        );
    let details = ui.painter().layout(
        summary,
        egui::FontId::proportional(12.0),
        colors.secondary,
        text_width,
    );
    let text_height = name.size().y + 3.0 + details.size().y;
    let height = min_height.max(text_height + 14.0);
    let (_, rect) = ui.allocate_space(vec2(width, height));
    let rect = rect.shrink2(vec2(0.0, 2.0)).with_min_x(rect.left() + 6.0);
    let (check, target) = rect.split_left_right_at_x(rect.left() + 32.0);
    let response = ui
        .interact(target, ui.id().with(group.category), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            active,
            &title,
        )
    });
    if active {
        ui.painter().rect(
            rect,
            6,
            settings_ui::accent_tint(ui.ctx()),
            (1.0, colors.accent.gamma_multiply(0.55)),
            egui::StrokeKind::Inside,
        );
        settings_ui::paint_icon(
            ui.painter(),
            SettingsIcon::ChevronRight,
            rect.right_center() - vec2(12.0, 0.0),
            14.0,
            colors.accent,
        );
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, 6, settings_ui::hover_fill(ui.ctx()));
    }
    if response.has_focus() {
        settings_ui::paint_focus_outline(ui, rect, 6.0);
    }
    if clicked_inside(&response) && response.interact_rect.is_positive() {
        actions.activate = Some(group.category);
    }
    let top = rect.center().y - text_height / 2.0;
    let y = top + name.rows[0].height() / 2.0;
    group_checkbox(
        ui,
        Rect::from_center_size(pos2(check.center().x, y), vec2(18.0, 20.0)),
        group,
        actions,
    );
    settings_ui::paint_icon(
        ui.painter(),
        icon,
        pos2(target.left() + 9.0, y),
        17.0,
        colors.secondary,
    );
    let origin = pos2(target.left() + 24.0, top);
    ui.painter().galley(
        origin + vec2(0.0, name.size().y + 3.0),
        details,
        colors.secondary,
    );
    ui.painter().galley(origin, name, colors.text);
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_description(category_description(group.category).as_ref());
    });
    response.on_hover_ui(|ui| {
        ui.label(category_description(group.category));
    })
}
