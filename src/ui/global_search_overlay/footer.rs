//! Status bar: the engine that answered, loading and limit notices, and the
//! keys the results list responds to.

use super::engine_picker::engine_name;
use super::index_status::{self, ServiceState};
use super::layout::{FOOTER_HEIGHT, PADDING_X};
use crate::app::global_search_state::GlobalSearchState;
use crate::app::shortcuts::ShortcutAction;
use crate::app::state::ImageViewerApp;
use crate::ui::theme;
use crate::workers::global_search_worker::{SearchEngine, SearchSource, MAX_SEARCH_RESULTS};
use eframe::egui::{self, text::LayoutJob, FontId, TextFormat};
use rust_i18n::t;

const TEXT_SIZE: f32 = 11.5;

/// The worker keeps loading pages after the first one.
pub(super) fn loading_more(app: &ImageViewerApp) -> bool {
    app.global_search.loading && app.global_search.requested_offset > 0
}

fn max_reached(search: &GlobalSearchState) -> bool {
    search.result_source == Some(SearchSource::Everything)
        && search.next_page.is_some()
        && search.service_results_loaded >= MAX_SEARCH_RESULTS
}

pub(super) fn render(ui: &mut egui::Ui, app: &ImageViewerApp) {
    let colors = theme::settings_colors(ui.ctx());
    let (row, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), FOOTER_HEIGHT),
        egui::Sense::hover(),
    );
    let inner = row.shrink2(egui::vec2(PADDING_X, 0.0));
    let font = FontId::proportional(TEXT_SIZE);

    let hints = ui
        .painter()
        .layout_job(hints_job(app, &font, colors.text, colors.secondary));
    let hints_fit = hints.size().x + 24.0 < inner.width() * 0.6;
    if hints_fit {
        ui.painter().galley(
            egui::pos2(
                inner.right() - hints.size().x,
                inner.center().y - hints.size().y / 2.0,
            ),
            hints.clone(),
            colors.secondary,
        );
    }

    let search = &app.global_search;
    let engine = match search.result_source {
        Some(SearchSource::Everything) => SearchEngine::Everything,
        Some(SearchSource::Mtt | SearchSource::MttFallback(_)) => SearchEngine::Mtt,
        None => search.engine,
    };
    let (status, warning) = if search.query.is_empty() {
        (None, false)
    } else if loading_more(app) {
        (
            Some(t!(
                "search.results_loaded",
                count = search.service_results_prefix_len
            )),
            false,
        )
    } else if max_reached(search) {
        (
            Some(t!("search.max_reached", count = MAX_SEARCH_RESULTS)),
            true,
        )
    } else if index_status::searches_mtt(search)
        && index_status::service_state(search) == ServiceState::Indexing
    {
        (Some(t!("search.state_indexing")), true)
    } else {
        (None, false)
    };
    let mut job = LayoutJob::default();
    job.append(engine_name(engine), 0.0, format(&font, colors.text));
    if let Some(status) = &status {
        job.append(" · ", 0.0, format(&font, colors.secondary));
        let color = if warning {
            colors.warning
        } else {
            colors.secondary
        };
        job.append(status, 0.0, format(&font, color));
    }
    let right = if hints_fit {
        inner.right() - hints.size().x - 24.0
    } else {
        inner.right()
    };
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - inner.left()).max(1.0));
    let galley = ui.painter().layout_job(job);
    let rect = egui::Rect::from_min_size(
        egui::pos2(inner.left(), inner.center().y - galley.size().y / 2.0),
        galley.size(),
    );
    let elided = galley.elided;
    ui.painter().galley(rect.min, galley, colors.text);
    if let (true, Some(status)) = (elided, status) {
        ui.interact(
            rect,
            ui.id().with("global_search_footer_status"),
            egui::Sense::hover(),
        )
        .on_hover_text(status.as_ref());
    }
}

fn format(font: &FontId, color: egui::Color32) -> TextFormat {
    TextFormat::simple(font.clone(), color)
}

/// Only keys the results list really handles; Preview follows its binding.
fn hints_job(
    app: &ImageViewerApp,
    font: &FontId,
    key: egui::Color32,
    label: egui::Color32,
) -> LayoutJob {
    let preview = app.shortcuts.label(ShortcutAction::PreviewSelected);
    let hints = [
        ("↑↓".to_owned(), t!("search.shortcut_navigate")),
        ("Enter".to_owned(), t!("search.shortcut_go_to")),
        (preview, t!("search.shortcut_preview")),
        ("Esc".to_owned(), t!("search.shortcut_close")),
    ];
    let mut job = LayoutJob::default();
    for (index, (keys, action)) in hints.iter().enumerate() {
        if index > 0 {
            job.append("   ", 0.0, format(font, label));
        }
        job.append(keys, 0.0, format(font, key));
        job.append(action, 5.0, format(font, label));
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::everything_search::Cursor;
    use crate::workers::global_search_worker::PageCursor;

    #[test]
    fn only_an_unfinished_bounded_everything_list_has_hit_the_limit() {
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.service_results_loaded = MAX_SEARCH_RESULTS;
        search.result_source = Some(SearchSource::Mtt);
        search.next_page = Some(PageCursor::Session(0));
        assert!(!max_reached(&search));
        search.result_source = Some(SearchSource::Everything);
        search.next_page = None;
        assert!(!max_reached(&search));
        search.next_page = Some(PageCursor::Everything(Cursor::test_boundary()));
        assert!(max_reached(&search));
    }
}
