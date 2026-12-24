//! Keep the cancel button still when the category wraps or its estimate arrives.

use super::*;
use crate::ui::components::cleanup_modal_frame::BUTTON_ROW_HEIGHT;
use crate::ui::components::copy_progress_panel::format_duration;
use settings_ui::{StatusVisual, Tone};

pub(super) fn show(
    ui: &mut Ui,
    state: &CleanupState,
    drive: &str,
    icons: &mut SvgIconManager,
    max_height: f32,
) -> ReviewActions {
    // Reserve space for a wrapped category and four lines of progress,
    // including an index estimate that can itself wrap at larger text sizes.
    let line = row_height(ui, 0.0, 12.5, 0.0);
    let minimum = vec2(380.0, 132.0 + 8.0 * line);
    ui.set_height(max_height.min(minimum.y));
    fitted(ui, minimum, |ui| {
        let mut close = header(ui, &state.phase, drive, icons, max_height < 520.0);
        let area = ui.available_rect_before_wrap().shrink2(vec2(16.0, 12.0));
        let (body, footer) = area.split_top_bottom_at_y(area.bottom() - BUTTON_ROW_HEIGHT);
        let mut status = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(body)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        render_scanning(state, &mut status);
        let mut buttons = ui.new_child(egui::UiBuilder::new().max_rect(footer));
        button_row(&mut buttons, |ui| {
            close |= secondary_button(ui, &t!("cleanup.cancel"));
        });
        ReviewActions {
            close,
            ..Default::default()
        }
    })
}

fn render_scanning(state: &CleanupState, ui: &mut Ui) {
    let progress = state
        .scan_progress
        .lock()
        .map(|progress| *progress)
        .unwrap_or_default();
    let categories = &state.review_categories;
    let title = match progress
        .category_index
        .and_then(|i| categories.get(i).map(|id| (i, *id)))
    {
        Some((index, category)) => t!(
            "cleanup.scan_category",
            index = index + 1,
            total = categories.len(),
            name = category_info(category).1
        ),
        None => t!("cleanup.scanning"),
    };
    let mut checked = t!("cleanup.scan_checked", count = progress.examined).into_owned();
    let current = progress.examined.saturating_sub(progress.category_start);
    // An index update may trail the live directory. Hide an outdated estimate.
    if let Some(total) = progress.category_indexed.filter(|&n| n >= current) {
        checked.push('\n');
        checked.push_str(&t!("cleanup.scan_indexed", count = current, total = total));
    }
    let found = t!(
        "cleanup.scan_progress",
        count = progress.entries_seen,
        size = crate::infrastructure::windows::formatting::format_size(progress.bytes_found)
    );
    let elapsed = format_duration(state.scan_started.elapsed());
    let details = format!(
        "{checked}\n{found}\n{}: {elapsed}",
        t!("copy_engine.elapsed")
    );
    settings_ui::status_message(ui, StatusVisual::Spinner, Tone::Accent, &title, &details);
}
