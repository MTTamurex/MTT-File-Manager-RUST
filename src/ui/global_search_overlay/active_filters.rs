//! Removable chips for the advanced filters that restrict the results, shown
//! even while the filter panel is hidden, and the follow-up of any change to
//! those filters.

use super::layout::CONTROL_RADIUS;
use super::query_dispatch;
use crate::app::global_search_state::advanced_filters::ActiveFilter;
use crate::app::global_search_state::{
    DriveFilter, GlobalSearchState, GlobalSearchTagFilter, RegexSearchError,
};
use crate::app::state::ImageViewerApp;
use crate::ui::components::settings_ui::{self, SettingsIcon};
use crate::ui::theme;
use eframe::egui::{self, Stroke, StrokeKind};
use rust_i18n::t;

const CHIP_HEIGHT: f32 = 24.0;
const TEXT_SIZE: f32 = 12.0;
const REMOVE_SIZE: f32 = 18.0;

/// The advanced filter values, to tell whether a frame changed them.
#[derive(Clone, PartialEq)]
pub(super) struct FilterSnapshot {
    drive: DriveFilter,
    tags: GlobalSearchTagFilter,
    sizes: (Option<u64>, Option<u64>),
    created: (Option<u64>, Option<u64>),
}

impl FilterSnapshot {
    pub(super) fn of(search: &GlobalSearchState) -> Self {
        Self {
            drive: search.drive_filter,
            tags: search.tag_filter.clone(),
            sizes: (search.min_size_mb, search.max_size_mb),
            created: (search.created_after, search.created_before),
        }
    }

    /// Applies a change made since this snapshot: the selection may point at
    /// rows that are filtered out, and a regex search that failed is retried
    /// (dates and tags are not part of the engine's own filter comparison).
    pub(super) fn apply_changes(&self, search: &mut GlobalSearchState, ctx: &egui::Context) {
        let now = Self::of(search);
        if &now == self {
            return;
        }
        search.clear_result_selection();
        if search.regex_error == Some(RegexSearchError::MatchFailed)
            && (now.tags != self.tags || now.created != self.created)
        {
            query_dispatch::schedule_typed_query(search, std::time::Instant::now());
        }
        ctx.request_repaint();
    }
}

/// Paints one line of chips, or nothing when no advanced filter is active.
pub(super) fn render(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    let active = app.global_search.active_filters();
    if active.is_empty() {
        return;
    }
    let mut removed = None;
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
        for filter in active {
            if chip(ui, &chip_label(app, filter)) {
                removed = Some(filter);
            }
        }
    });
    if let Some(filter) = removed {
        app.global_search.remove_filter(filter);
    }
}

fn chip_label(app: &ImageViewerApp, filter: ActiveFilter) -> String {
    let search = &app.global_search;
    match filter {
        ActiveFilter::Drive(drive) => {
            t!("search.chip_drive", value = format!("{drive}:")).into_owned()
        }
        ActiveFilter::AnyTag => {
            t!("search.chip_tag", value = t!("search.filter_tag_any")).into_owned()
        }
        ActiveFilter::Tag(id) => {
            let name = app
                .tag_definitions
                .get(&id)
                .map_or_else(|| id.to_string(), |tag| tag.name.clone());
            t!("search.chip_tag", value = name).into_owned()
        }
        ActiveFilter::MinSizeMb(size) => t!("search.chip_min_size", value = size).into_owned(),
        ActiveFilter::MaxSizeMb(size) => t!("search.chip_max_size", value = size).into_owned(),
        ActiveFilter::CreatedAfter => t!(
            "search.chip_after",
            value = search.created_after_text.as_str()
        )
        .into_owned(),
        ActiveFilter::CreatedBefore => t!(
            "search.chip_before",
            value = search.created_before_text.as_str()
        )
        .into_owned(),
    }
}

/// Returns true when the chip's remove button was clicked.
fn chip(ui: &mut egui::Ui, label: &str) -> bool {
    let colors = theme::settings_colors(ui.ctx());
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        egui::FontId::proportional(TEXT_SIZE),
        colors.text,
    );
    let width = 10.0 + galley.size().x + 4.0 + REMOVE_SIZE + 3.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, CHIP_HEIGHT), egui::Sense::hover());
    let remove_rect = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 3.0 - REMOVE_SIZE / 2.0, rect.center().y),
        egui::Vec2::splat(REMOVE_SIZE),
    );
    let remove_label = t!("search.chip_remove");
    let remove = ui
        .interact(
            remove_rect,
            ui.id().with(("global_search_chip", label)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(remove_label.as_ref());
    if ui.is_rect_visible(rect) {
        ui.painter().rect(
            rect,
            CHIP_HEIGHT / 2.0,
            settings_ui::accent_tint(ui.ctx()),
            Stroke::new(1.0, colors.card_border),
            StrokeKind::Inside,
        );
        ui.painter().galley(
            egui::pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0),
            galley,
            colors.text,
        );
        let active = remove.hovered() || remove.has_focus();
        if active {
            ui.painter()
                .rect_filled(remove_rect, CONTROL_RADIUS * 2.0, colors.control_hover);
        }
        settings_ui::paint_icon(
            ui.painter(),
            SettingsIcon::Close,
            remove_rect.center(),
            11.0,
            if active {
                colors.text
            } else {
                colors.secondary
            },
        );
        if remove.has_focus() {
            settings_ui::paint_focus_outline(ui, remove_rect, CONTROL_RADIUS * 2.0);
        }
    }
    remove.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            ui.is_enabled(),
            format!("{remove_label}: {label}"),
        )
    });
    remove.clicked()
}
