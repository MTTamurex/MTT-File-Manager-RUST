use eframe::egui;
use rust_i18n::t;

use crate::app::{global_search_state::GlobalSearchState, state::ImageViewerApp};
use crate::infrastructure::everything_search::Unavailable;
use crate::workers::global_search_worker::{SearchEngine, SearchSource};

pub(super) fn regex_hint(search: &GlobalSearchState) -> String {
    if search.engine == SearchEngine::Everything
        && !matches!(search.result_source, Some(SearchSource::MttFallback(_)))
    {
        t!("search.regex_hint_everything").into_owned()
    } else {
        t!("search.regex_hint").into_owned()
    }
}

/// Returns whether the MTT index status belongs beside the search header.
pub(super) fn render(ui: &mut egui::Ui, app: &mut ImageViewerApp) -> bool {
    let original = app.global_search.engine;
    egui::ComboBox::from_id_salt("global_search_engine")
        .selected_text(match original {
            SearchEngine::Mtt => "MTT",
            SearchEngine::Everything => "Everything",
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut app.global_search.engine, SearchEngine::Mtt, "MTT");
            ui.selectable_value(
                &mut app.global_search.engine,
                SearchEngine::Everything,
                "Everything",
            );
        })
        .response
        .on_hover_text(t!("search.engine"));

    if app.global_search.engine != original {
        app.context_menu.close();
        app.global_search.clear_transient_results();
        app.global_search.result_source = None;
        app.global_search.focus_request = true;
        if !app.global_search.query.is_empty() {
            super::query_dispatch::schedule_typed_query(
                &mut app.global_search,
                std::time::Instant::now(),
            );
        } else {
            app.global_search.invalidate_search();
        }
        app.save_global_search_engine_preference();
        ui.ctx().request_repaint();
    }

    match app.global_search.result_source {
        Some(SearchSource::MttFallback(reason)) => {
            let message = match reason {
                Unavailable::Missing => t!("search.everything_missing"),
                Unavailable::Loading => t!("search.everything_loading"),
                Unavailable::Unresponsive => t!("search.everything_unresponsive"),
                Unavailable::IndexChanged => t!("search.everything_index_changed"),
            };
            ui.label(egui::RichText::new(message).size(11.0));
            true
        }
        _ => app.global_search.engine == SearchEngine::Mtt,
    }
}
