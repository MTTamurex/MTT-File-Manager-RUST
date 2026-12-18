//! Analyzer toolbar: segmented metric selector, subtree search box, the
//! Filters toggle and the combined filter controls (plan sections 2, 3 and 5).
//!
//! Everything here only mutates draft state; actual recomputation happens in
//! the query worker after the debounce handled by
//! [`DiskAnalysisState::sync_query_jobs`].

mod filters;
mod search;

use super::style::ActionButton;
use crate::app::disk_analysis_query::SizeMetric;
use crate::app::disk_analysis_state::{DiskAnalysisState, LargestColumn};
use crate::ui::components::settings_ui::{self, SettingsIcon};
use eframe::egui;
use filters::render_filter_row;
use rust_i18n::t;
use search::{handle_search_shortcuts, render_search_field, render_search_results_popup};

pub const SEARCH_TEXT_EDIT_ID: &str = "disk_analysis_search_edit";

const SEARCH_MIN_W: f32 = 180.0;

/// Toolbar row (metric, search, filters), the optional filter row and the
/// search results popup. Returns the popup rectangle when it is open.
pub fn render_toolbar(state: &mut DiskAnalysisState, ui: &mut egui::Ui) -> Option<egui::Rect> {
    handle_search_shortcuts(state, ui);

    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;

        // ---- Metric segmented control ----------------------------------
        let metric_before = state.metric;
        let metric_after = render_metric_selector(state, ui);
        if metric_after != metric_before {
            // Largest rows depend on the weight basis; reschedule them.
            state.sync_query_jobs();
        }

        // ---- Filters (right) and search (fills the rest) ----------------
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let tooltip = if state.filters_visible {
                t!("disk_analysis.filters_hide")
            } else {
                t!("disk_analysis.filters_show")
            };
            if ActionButton::new(&t!("disk_analysis.filters_show"))
                .icon(SettingsIcon::Sliders)
                .tooltip(&tooltip)
                .selected(state.filters_visible)
                .badge(state.filter.is_active())
                .show(ui)
                .clicked()
            {
                state.filters_visible = !state.filters_visible;
            }
            // Too narrow beside the other controls: the field gets its own row.
            let width = ui.available_width();
            (width >= SEARCH_MIN_W).then(|| render_search_field(state, ui, width))
        })
        .inner
    });
    let search_rect = match row.inner {
        Some(rect) => rect,
        None => {
            ui.add_space(8.0);
            render_search_field(state, ui, ui.available_width())
        }
    };

    if state.filters_visible {
        ui.add_space(8.0);
        render_filter_row(state, ui);
    }

    ui.add_space(8.0);
    render_search_results_popup(state, ui, search_rect)
}

fn render_metric_selector(state: &mut DiskAnalysisState, ui: &mut egui::Ui) -> SizeMetric {
    const METRICS: [SizeMetric; 3] = [
        SizeMetric::Allocated,
        SizeMetric::Logical,
        SizeMetric::FileCount,
    ];
    let labels = [
        t!("disk_analysis.metric_allocated"),
        t!("disk_analysis.metric_logical"),
        t!("disk_analysis.metric_files"),
    ];
    let hints = [
        t!("disk_analysis.metric_allocated_hint"),
        t!("disk_analysis.metric_logical_hint"),
        t!("disk_analysis.metric_files_hint"),
    ];
    let current = METRICS.iter().position(|&m| m == state.metric).unwrap_or(0);
    let selected = settings_ui::segmented_choice_with_tooltips(
        ui,
        &labels.each_ref().map(|label| label.as_ref()),
        &hints.each_ref().map(|hint| hint.as_ref()),
        current,
    )
    .map_or(state.metric, |index| METRICS[index]);
    if state.metric != selected {
        state.metric = selected;
        state.reset_largest_sort(match selected {
            SizeMetric::Allocated => LargestColumn::Allocated,
            SizeMetric::Logical => LargestColumn::Logical,
            SizeMetric::FileCount => LargestColumn::Files,
        });
    }
    selected
}
/// Activate one search hit per plan section 5: directories drill in, files
/// open their parent folder and get a persistent highlight; the bottom panel
/// scrolls to the matching row when present.
pub fn activate_result(state: &mut DiskAnalysisState, idx: u32) -> bool {
    let Some(model) = state.model.clone() else {
        return false;
    };
    let Some(node) = model.nodes.get(idx as usize) else {
        return false;
    };
    let is_dir = node.is_dir;
    if is_dir {
        if !state.navigate_to(idx) {
            return false;
        }
        state.selected = None;
    } else if state.reveal_file(idx) {
        // Ask the Largest tab to scroll this row into view next frame.
        if let Some(pos) = state.largest_rows.iter().position(|&r| r == idx) {
            state.largest_scroll_to_row = Some(pos);
        }
    } else {
        return false;
    }
    state.search_text.clear();
    state.mark_search_changed();
    state.search_open = false;
    true
}

#[cfg(test)]
mod tests {
    use super::render_toolbar;
    use crate::app::disk_analysis_state::DiskAnalysisState;
    use eframe::egui;

    #[test]
    fn narrow_toolbars_move_the_search_field_to_its_own_row_instead_of_overflowing() {
        let height = |width: f32| {
            let ctx = crate::ui::components::settings_ui::context_with_icon_font();
            let mut state = DiskAnalysisState::new();
            let mut height = 0.0;
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_max_width(width);
                render_toolbar(&mut state, ui);
                assert!(
                    ui.min_rect().width() <= width + 1.0,
                    "Toolbar exceeds {width}: {:?}",
                    ui.min_rect()
                );
                height = ui.min_rect().height();
            });
            height
        };
        assert!(height(500.0) > height(1200.0));
    }
}
