use std::time::Duration;

use mtt_search_protocol::name_query::NameQuery;
use mtt_search_protocol::search_pattern::SearchMode;

use super::{GlobalSearchInteractionTarget, GlobalSearchState, RegexSearchError};
use crate::workers::global_search_worker::{SearchEngine, SearchSource};

impl GlobalSearchState {
    pub(crate) fn uses_everything_regex(&self) -> bool {
        self.engine == SearchEngine::Everything && self.search_mode == SearchMode::Regex
    }

    pub(crate) fn allows_tagged_supplement(&self) -> bool {
        self.engine != SearchEngine::Everything
            || matches!(self.result_source, Some(SearchSource::MttFallback(_)))
    }

    pub(crate) fn refreshing_everything_results(&self) -> bool {
        self.engine == SearchEngine::Everything
            && self.result_source == Some(SearchSource::Everything)
            && self.loading
            && self.requested_offset == 0
            && !self.results.is_empty()
    }

    pub(crate) fn can_act_on_search_results(&self) -> bool {
        !self.everything_view.waiting() && !self.refreshing_everything_results()
    }

    /// Run when visibility changes, including when a late date hides the last
    /// row. A hidden rename editor would otherwise block the next page.
    pub fn retain_valid_result_selection(&mut self) {
        let count = self.result_count();
        let filtered = &self.cached_filtered_indices;
        let all_visible = self.everything_view.is_active() || filtered.len() == count;
        // The filter cache is in ascending source order even for sorted views.
        let visible =
            |index| index < count && (all_visible || filtered.binary_search(&index).is_ok());
        self.selected_indices.retain(|&index| visible(index));
        if self.selected_index.is_some_and(|index| !visible(index)) {
            self.selected_index = self.selected_indices.iter().copied().next();
        }
        if self.selection_anchor.is_some_and(|index| !visible(index)) {
            self.selection_anchor = self.selected_index;
        }
        if self
            .rename_state
            .as_ref()
            .is_some_and(|rename| !visible(rename.source_index))
        {
            self.rename_state = None;
            self.interaction_target = GlobalSearchInteractionTarget::Results;
        }
    }

    pub(crate) fn expire_search_if_due(&mut self, timeout: Duration) -> bool {
        if !self.loading
            || self.pending_query_dispatch_at.is_some()
            || self.in_flight_started_at.is_none_or(|started_at| {
                started_at
                    .max(self.last_search_progress_at.unwrap_or(started_at))
                    .elapsed()
                    < timeout
            })
        {
            return false;
        }
        self.time_out_search();
        true
    }

    pub(crate) fn time_out_search(&mut self) {
        if self.everything_view.waiting() {
            self.everything_view.stop();
            self.clear_result_selection();
        }
        if self.refreshing_everything_results() {
            self.clear_transient_results();
        }
        self.invalidate_search();
        self.loading = false;
        self.in_flight_query = None;
        self.in_flight_started_at = None;
        self.next_page = None;
        self.total_matches = None;
        if self.search_mode == SearchMode::Regex {
            self.cancel_tagged_results_request();
            self.regex_error = Some(RegexSearchError::TimedOut);
        }
    }

    /// Start a new query from the rows already on screen: rows that also match
    /// `query` stay (they are results of it too), the rest go. The list
    /// narrows on the keystroke instead of blanking until the first page of
    /// the new search replaces it.
    pub(crate) fn retain_results_matching(&mut self, matcher: &NameQuery) {
        self.cancel_tagged_results_request();
        // An already empty list keeps its "searching" delay running, so the
        // indicator does not restart (blink) on every keystroke.
        if !self.results.is_empty() {
            self.empty_results_loading_since = None;
        }
        let service_len = self.service_results_prefix_len.min(self.results.len());
        let mut position = 0;
        let mut kept_service_rows = 0;
        self.results.retain(|result| {
            let keep = matcher.matches(&result.name);
            if keep && position < service_len {
                kept_service_rows += 1;
            }
            position += 1;
            keep
        });
        self.service_results_prefix_len = kept_service_rows;
        self.service_results_loaded = 0;
        self.next_page = None;
        self.total_matches = None;

        // Row indices changed.
        self.clear_result_selection();
        self.cached_filtered_indices.clear();
        if self.drive_filter.is_all() {
            self.cached_available_drives.clear();
        }
        self.reset_sort_metadata_for_current_results();
        self.results_generation = self.results_generation.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use mtt_search_protocol::SearchResultItem;

    use super::{Duration, GlobalSearchState, RegexSearchError, SearchMode};

    fn row(name: &str) -> SearchResultItem {
        SearchResultItem {
            name: name.into(),
            full_path: format!(r"C:\Data\{name}"),
            is_dir: false,
            size: 0,
        }
    }

    #[test]
    fn typing_keeps_rows_that_still_match_and_their_service_prefix() {
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.results = vec![
            row("report.txt"),
            row("readme.md"),
            row("report-tagged.txt"),
        ];
        search.service_results_prefix_len = 2;
        search.selected_index = Some(1);

        let matcher = super::NameQuery::new("repo");
        search.retain_results_matching(&matcher);

        let names: Vec<_> = search.results.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["report.txt", "report-tagged.txt"]);
        assert_eq!(search.service_results_prefix_len, 1);
        assert_eq!(search.selected_index, None);
        assert!(search.next_page.is_none());
    }

    #[test]
    fn sorting_pages_keeps_equal_names_in_source_order_and_ignores_tooltip_dates() {
        use crate::app::global_search_state::{GlobalSearchSortMode, GlobalSearchTagFilter};
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.sort_mode = GlobalSearchSortMode::Name;
        search.results = vec![row("b.ts"), row("a.ts")];
        let sort = |search: &mut GlobalSearchState| {
            search.ensure_sorted_indices(&Default::default(), 0, &GlobalSearchTagFilter::All);
        };
        sort(&mut search);
        assert_eq!(search.cached_sorted_indices, [1, 0]);
        let mut another = row("B.ts");
        another.full_path = r"D:\Data\B.ts".into();
        search.results.push(another);
        search.results_generation += 1;
        sort(&mut search);
        assert_eq!(search.cached_sorted_indices, [1, 0, 2]);
        search.sort_descending = true;
        sort(&mut search);
        assert_eq!(search.cached_sorted_indices, [0, 2, 1]);
        let key = search.sort_cache_key.clone();
        search.apply_created_metadata(&row("a.ts").full_path, Some(50));
        sort(&mut search);
        assert_eq!(search.sort_cache_key, key);
    }

    #[test]
    fn date_filter_hiding_the_last_row_releases_the_editor_for_pagination() {
        use crate::app::global_search_state::{
            GlobalSearchInteractionTarget, GlobalSearchRenameState, GlobalSearchTagFilter,
            RenameFocus,
        };
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.results = vec![row("a.ts"), row("b.ts")];
        search.created_after = Some(100);
        search.select_single_result(0);
        search.toggle_result_selection(1);
        search.apply_created_metadata(&row("b.ts").full_path, Some(50));
        let filter = |search: &mut GlobalSearchState| {
            search.ensure_sorted_indices(&Default::default(), 0, &GlobalSearchTagFilter::All);
        };
        filter(&mut search);
        assert_eq!(search.selected_indices, [0].into_iter().collect());
        assert_eq!(search.selected_index, Some(0));
        assert_eq!(search.selection_anchor, Some(0));
        search.rename_state = Some(GlobalSearchRenameState {
            source_index: 0,
            path: row("a.ts").full_path,
            original_name: "a.ts".into(),
            text: "edited.ts".into(),
            is_dir: false,
            focus: RenameFocus::Editing,
        });
        search.interaction_target = GlobalSearchInteractionTarget::RenameInput;
        search.apply_created_metadata(&row("a.ts").full_path, Some(50));
        filter(&mut search);
        assert!(search.cached_sorted_indices.is_empty());
        assert!(search.selected_indices.is_empty());
        assert!(search.rename_state.is_none());
        assert_eq!(
            search.interaction_target,
            GlobalSearchInteractionTarget::Results
        );
    }

    #[test]
    fn regex_timeout_invalidates_pending_responses_and_preserves_partial_results() {
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.search_mode = SearchMode::Regex;
        search.loading = true;
        search.in_flight_started_at = Some(std::time::Instant::now() - Duration::from_secs(12));
        search.results = vec![row("file.txt")];
        search.total_matches = Some(100);
        search.next_page = Some(crate::workers::global_search_worker::PageCursor::Session(1));
        let previous = search.search_cancellation.clone();
        assert!(!search.expire_search_if_due(Duration::from_secs(60)));
        search.last_search_progress_at = Some(std::time::Instant::now());
        assert!(!search.expire_search_if_due(Duration::from_secs(10)));
        search.last_search_progress_at = None;
        assert!(search.expire_search_if_due(Duration::from_secs(10)));
        assert_eq!(search.regex_error, Some(RegexSearchError::TimedOut));
        assert!(previous.is_cancelled());
        assert!(!search.loading);
        assert!(search.next_page.is_none());
        assert!(search.total_matches.is_none());
        assert_eq!(search.results.len(), 1);
    }
}
