use eframe::egui;
use rust_i18n::t;
use std::borrow::Cow;

use crate::app::{global_search_state::GlobalSearchState, state::ImageViewerApp};
use crate::infrastructure::everything_search::Unavailable;
use crate::workers::global_search_worker::{SearchEngine, SearchSource};

const ENGINES: [(SearchEngine, &str); 2] = [
    (SearchEngine::Mtt, "MTT"),
    (SearchEngine::Everything, "Everything"),
];

pub(super) fn engine_name(engine: SearchEngine) -> &'static str {
    ENGINES
        .iter()
        .find(|(candidate, _)| *candidate == engine)
        .map_or("MTT", |(_, name)| name)
}

pub(super) fn regex_hint(search: &GlobalSearchState) -> String {
    if search.engine == SearchEngine::Everything
        && !matches!(search.result_source, Some(SearchSource::MttFallback(_)))
    {
        t!("search.regex_hint_everything").into_owned()
    } else {
        t!("search.regex_hint").into_owned()
    }
}

/// Why Everything was selected but MTT answered, if it did.
pub(super) fn fallback_message(search: &GlobalSearchState) -> Option<Cow<'static, str>> {
    let Some(SearchSource::MttFallback(reason)) = search.result_source else {
        return None;
    };
    Some(match reason {
        Unavailable::Missing => t!("search.everything_missing"),
        Unavailable::Loading => t!("search.everything_loading"),
        Unavailable::Unresponsive => t!("search.everything_unresponsive"),
        Unavailable::IndexChanged => t!("search.everything_index_changed"),
    })
}

/// A combo box as wide as its longest engine name.
pub(super) fn render(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    let original = app.global_search.engine;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let widest = ENGINES
        .iter()
        .map(|(_, name)| {
            ui.painter()
                .layout_no_wrap((*name).to_owned(), font.clone(), egui::Color32::WHITE)
                .size()
                .x
        })
        .fold(0.0, f32::max);
    // Room for the button padding and the drop-down arrow.
    let width = widest + 2.0 * ui.spacing().button_padding.x + ui.spacing().icon_width + 4.0;
    egui::ComboBox::from_id_salt("global_search_engine")
        .popup_style(crate::ui::theme::stable_menu_rows.into())
        .width(width)
        .selected_text(engine_name(original))
        .show_ui(ui, |ui| {
            for (engine, name) in ENGINES {
                ui.selectable_value(&mut app.global_search.engine, engine, name);
            }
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
}
