//! What the results area says when it has no rows to show. Each state is
//! derived from what the search actually reported; none is assumed.

use super::index_status::{self, ServiceState};
use crate::app::global_search_state::{GlobalSearchCategory, GlobalSearchState, RegexSearchError};
use crate::ui::components::settings_ui::{self, SettingsIcon, StatusVisual, Tone};
use eframe::egui;
use rust_i18n::t;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EmptyState {
    /// No query yet.
    Start,
    Searching,
    /// The service is still starting or does not answer.
    ServiceStarting,
    Unavailable,
    /// No drive is indexed, so there was nothing to search.
    NothingIndexed,
    InvalidRegex,
    Error(RegexSearchError),
    NoResults {
        indexing: bool,
    },
    /// The engine found results, but the filters hide all of them.
    Filtered,
}

/// `waiting_visible` is whether a search in progress has lasted long enough
/// to say so; before that, nothing is shown to avoid flicker.
pub(super) fn empty_state(
    search: &GlobalSearchState,
    waiting: bool,
    waiting_visible: bool,
) -> Option<EmptyState> {
    if search.query.is_empty() {
        return Some(EmptyState::Start);
    }
    if let Some(error) = search.regex_error {
        return Some(match error {
            RegexSearchError::InvalidPattern => EmptyState::InvalidRegex,
            other => EmptyState::Error(other),
        });
    }
    if waiting {
        return waiting_visible.then_some(EmptyState::Searching);
    }
    // The engine applies the category, drive, size and date filters itself,
    // so filtered-out results may never arrive.
    let filtered =
        search.category != GlobalSearchCategory::All || !search.active_filters().is_empty();
    if !search.results.is_empty() || filtered {
        return Some(EmptyState::Filtered);
    }
    if index_status::mtt_searches_nothing(search) {
        return Some(EmptyState::NothingIndexed);
    }
    let mtt = index_status::searches_mtt(search);
    Some(match mtt.then(|| index_status::service_state(search)) {
        Some(ServiceState::Starting) => EmptyState::ServiceStarting,
        Some(ServiceState::Offline) => EmptyState::Unavailable,
        Some(ServiceState::Indexing) => EmptyState::NoResults { indexing: true },
        Some(ServiceState::Ready) | None => EmptyState::NoResults { indexing: false },
    })
}

pub(super) fn render(ui: &mut egui::Ui, rect: egui::Rect, state: EmptyState) {
    let (visual, tone, title, body): (_, _, Cow<str>, Cow<str>) = match state {
        EmptyState::Start => (
            StatusVisual::Icon(SettingsIcon::Search),
            Tone::Accent,
            t!("search.state_start_title"),
            t!("search.state_start_body"),
        ),
        EmptyState::Searching => (
            StatusVisual::Spinner,
            Tone::Accent,
            t!("search.searching"),
            t!("search.state_searching_body"),
        ),
        EmptyState::ServiceStarting => (
            StatusVisual::Spinner,
            Tone::Muted,
            t!("search.state_unavailable_title"),
            t!("search.service_starting"),
        ),
        EmptyState::Unavailable => (
            StatusVisual::Icon(SettingsIcon::Warning),
            Tone::Warning,
            t!("search.state_unavailable_title"),
            t!("search.state_unavailable_body"),
        ),
        EmptyState::NothingIndexed => (
            StatusVisual::Icon(SettingsIcon::Database),
            Tone::Warning,
            t!("search.state_nothing_indexed_title"),
            t!("search.indexing_off"),
        ),
        EmptyState::InvalidRegex => (
            StatusVisual::Icon(SettingsIcon::Close),
            Tone::Error,
            t!("search.state_regex_invalid_title"),
            t!("search.regex_invalid"),
        ),
        EmptyState::Error(error) => (
            StatusVisual::Icon(SettingsIcon::Warning),
            Tone::Error,
            t!("search.state_error_title"),
            match error {
                RegexSearchError::InvalidPattern => t!("search.regex_invalid"),
                RegexSearchError::MatchFailed => t!("search.regex_match_failed"),
                RegexSearchError::TimedOut => t!("search.regex_timed_out"),
                RegexSearchError::UnsupportedService => t!("search.regex_unsupported"),
            },
        ),
        EmptyState::NoResults { indexing } => (
            StatusVisual::Icon(SettingsIcon::Search),
            Tone::Muted,
            t!("search.no_results"),
            if indexing {
                t!("search.state_indexing")
            } else {
                t!("search.state_no_results_body")
            },
        ),
        EmptyState::Filtered => (
            StatusVisual::Icon(SettingsIcon::Sliders),
            Tone::Muted,
            t!("search.no_results_filtered"),
            t!("search.state_filtered_body"),
        ),
    };
    let mut area = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink(16.0))
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    area.add_space((rect.height() * 0.3 - 30.0).max(8.0));
    settings_ui::status_message(&mut area, visual, tone, &title, &body);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workers::global_search_worker::SearchSource;

    fn state(query: &str) -> GlobalSearchState {
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.query = query.into();
        search.available = true;
        search.service_available = true;
        search.total_indexed = 10;
        search
    }

    fn item() -> mtt_search_protocol::SearchResultItem {
        mtt_search_protocol::SearchResultItem {
            name: "file.txt".into(),
            full_path: r"C:\Folder\file.txt".into(),
            is_dir: false,
            size: 1,
        }
    }

    #[test]
    fn errors_are_never_reported_as_empty_results() {
        let mut search = state("[");
        search.regex_error = Some(RegexSearchError::InvalidPattern);
        assert_eq!(
            empty_state(&search, false, false),
            Some(EmptyState::InvalidRegex)
        );
        search.regex_error = Some(RegexSearchError::MatchFailed);
        assert_eq!(
            empty_state(&search, true, true),
            Some(EmptyState::Error(RegexSearchError::MatchFailed))
        );
    }

    #[test]
    fn searching_appears_only_after_the_delay() {
        let search = state("report");
        assert_eq!(empty_state(&search, true, false), None);
        assert_eq!(
            empty_state(&search, true, true),
            Some(EmptyState::Searching)
        );
        assert_eq!(empty_state(&state(""), true, true), Some(EmptyState::Start));
    }

    #[test]
    fn filtered_out_results_differ_from_no_results() {
        let mut search = state("report");
        search.result_source = Some(SearchSource::Mtt);
        assert_eq!(
            empty_state(&search, false, false),
            Some(EmptyState::NoResults { indexing: false })
        );
        search.results.push(item());
        assert_eq!(
            empty_state(&search, false, false),
            Some(EmptyState::Filtered)
        );
        search.results.clear();
        search.category = GlobalSearchCategory::Images;
        assert_eq!(
            empty_state(&search, false, false),
            Some(EmptyState::Filtered)
        );
    }

    #[test]
    fn mtt_service_problems_are_reported_but_not_for_everything() {
        let mut search = state("report");
        search.service_available = false;
        // Past the service's startup grace period.
        let Some(opened_at) = search
            .opened_at
            .checked_sub(std::time::Duration::from_secs(60))
        else {
            return;
        };
        search.opened_at = opened_at;
        search.result_source = Some(SearchSource::Mtt);
        assert_eq!(
            empty_state(&search, false, false),
            Some(EmptyState::Unavailable)
        );
        search.result_source = Some(SearchSource::Everything);
        assert_eq!(
            empty_state(&search, false, false),
            Some(EmptyState::NoResults { indexing: false })
        );
    }
}
