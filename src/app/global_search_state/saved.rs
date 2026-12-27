//! Only search criteria are persisted. Result pages, expanded tag trees,
//! selections and cancellation tokens belong to a single execution.
mod dialog;
pub(crate) use dialog::{Action, Entry, SavedPopup, SavedSearches, Status};

use super::{
    GlobalSearchCategory, GlobalSearchFilters, GlobalSearchSortMode, GlobalSearchState,
    GlobalSearchTagFilter, RegexSearchError,
};
use crate::application::grouping::unix_to_local_date;
use crate::domain::date_format::{date_format, DateFormat};
use crate::workers::global_search_worker::SearchEngine;
use mtt_search_protocol::search_pattern::{SearchMode, SearchPattern};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedSearch {
    pub query: String,
    pub engine: SearchEngine,
    pub regex: bool,
    pub filters: GlobalSearchFilters,
    pub sort_mode: GlobalSearchSortMode,
    pub sort_descending: bool,
}

const MAX_DEFINITION_BYTES: usize = 1024 * 1024;

impl GlobalSearchTagFilter {
    pub(crate) fn tags_available(&self, exists: impl Fn(&i64) -> bool) -> bool {
        match self {
            Self::Selected(ids) => !ids.is_empty() && ids.iter().all(exists),
            _ => true,
        }
    }
}

impl SavedSearch {
    pub fn capture(search: &GlobalSearchState) -> Self {
        Self {
            query: search.query.clone(),
            engine: search.engine,
            regex: search.search_mode == SearchMode::Regex,
            filters: search.filters_with_tags(&search.tag_filter),
            sort_mode: search.sort_mode,
            sort_descending: search.sort_descending,
        }
    }

    fn mode(&self) -> SearchMode {
        if self.regex {
            SearchMode::Regex
        } else {
            SearchMode::Text
        }
    }

    // Everything can take longer queries directly. App tags and filtered
    // regexes use the paged worker, which has the same limit as MTT.
    fn supports_long_query(
        engine: SearchEngine,
        mode: SearchMode,
        f: &GlobalSearchFilters,
    ) -> bool {
        engine == SearchEngine::Everything
            && f.tag_filter == GlobalSearchTagFilter::All
            && (mode != SearchMode::Regex
                || (f.category == GlobalSearchCategory::All
                    && f.drive_filter.is_none()
                    && f.min_size_mb.is_none()
                    && f.max_size_mb.is_none()
                    && f.created_after.is_none()
                    && f.created_before.is_none()))
    }

    /// Check the live controls without revalidating dates and tag selections
    /// produced by the pickers. For regexes, wait for the first engine reply.
    pub fn can_save(search: &GlobalSearchState) -> bool {
        !search.query.is_empty()
            && search.regex_error != Some(RegexSearchError::InvalidPattern)
            && !(search.search_mode == SearchMode::Regex
                && search.loading
                && search.requested_offset == 0)
            && (search.created_after_text.is_empty() || search.created_after.is_some())
            && (search.created_before_text.is_empty() || search.created_before.is_some())
            && Self::valid_criteria(
                SearchPattern {
                    text: &search.query,
                    mode: search.search_mode,
                },
                search.engine,
                &search.filters_with_tags(&search.tag_filter),
            )
    }

    fn valid_criteria(
        pattern: SearchPattern<'_>,
        engine: SearchEngine,
        f: &GlobalSearchFilters,
    ) -> bool {
        if pattern.text.len() > MAX_DEFINITION_BYTES
            || (pattern.text.len() > mtt_search_protocol::MAX_QUERY_TEXT_LEN
                && !Self::supports_long_query(engine, pattern.mode, f))
            || pattern.is_empty()
            || pattern.text.contains('\0')
        {
            return false;
        }
        f.drive_filter.is_none_or(|d| d.is_ascii_uppercase())
            && f.min_size_mb
                .zip(f.max_size_mb)
                .is_none_or(|(min, max)| min <= max)
            && f.created_after
                .zip(f.created_before)
                .is_none_or(|(start, end)| start <= end)
            && [f.min_size_mb, f.max_size_mb]
                .into_iter()
                .flatten()
                .all(|mb| (1..=10_000_000).contains(&mb))
    }

    /// Full checks run on the storage worker for both new and existing rows.
    fn valid(&self) -> bool {
        let pattern = SearchPattern {
            text: &self.query,
            mode: self.mode(),
        };
        if !Self::valid_criteria(pattern, self.engine, &self.filters) {
            return false;
        }
        if let GlobalSearchTagFilter::Selected(ids) = &self.filters.tag_filter {
            let mut seen = rustc_hash::FxHashSet::default();
            if ids.is_empty() || !ids.iter().all(|id| seen.insert(*id)) {
                return false;
            }
        }
        if [self.filters.created_after, self.filters.created_before]
            .into_iter()
            .flatten()
            .any(|ts| unix_to_local_date(ts).is_none())
        {
            return false;
        }
        // Everything parses its own expressions and accepts different syntax.
        self.engine != SearchEngine::Mtt || !self.regex || pattern.compile().is_ok()
    }

    fn encode(&self) -> Option<String> {
        if !self.valid() {
            return None;
        }
        serde_json::to_string(self)
            .ok()
            .filter(|v| v.len() <= MAX_DEFINITION_BYTES)
    }

    fn decode(json: &str) -> Option<Self> {
        if json.len() > MAX_DEFINITION_BYTES {
            return None;
        }
        serde_json::from_str::<Self>(json).ok().filter(Self::valid)
    }

    pub fn restore(&self, search: &mut GlobalSearchState) {
        search.query.clone_from(&self.query);
        search.engine = self.engine;
        search.search_mode = self.mode();
        search.sort_mode = self.sort_mode;
        search.sort_descending = self.sort_descending;
        let filters = &self.filters;
        search.category = filters.category;
        search.drive_filter = filters.drive_filter;
        search.min_size_mb = filters.min_size_mb;
        search.max_size_mb = filters.max_size_mb;
        search.tag_filter.clone_from(&filters.tag_filter);
        search.created_after = filters.created_after;
        search.created_before = filters.created_before;
        let format = date_format();
        search.created_after_input_format = format;
        search.created_before_input_format = format;
        search.created_after_text = date_text(filters.created_after, format);
        search.created_before_text = date_text(filters.created_before, format);
    }
}

pub(crate) fn date_text(timestamp: Option<u64>, format: DateFormat) -> String {
    timestamp
        .and_then(unix_to_local_date)
        .map(|date| format.format(date.year, date.month, date.day))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> GlobalSearchState {
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        GlobalSearchState::new(sender, receiver)
    }

    #[test]
    fn round_trip_restores_the_selected_tags_and_all_options_without_results() {
        let mut search = state();
        search.query = r"^file\d+\.txt$".into();
        search.engine = SearchEngine::Everything;
        search.search_mode = SearchMode::Regex;
        search.sort_mode = GlobalSearchSortMode::ModifiedDate;
        search.sort_descending = true;
        search.category = GlobalSearchCategory::Documents;
        search.drive_filter = Some('D');
        search.tag_filter = GlobalSearchTagFilter::Selected(vec![4, 5]);
        search.min_size_mb = Some(1);
        search.max_size_mb = Some(50);
        search.created_after = Some(1_700_000_000);
        search.created_before = Some(1_701_000_000);
        search.results.push(mtt_search_protocol::SearchResultItem {
            name: "result.txt".into(),
            full_path: r"D:\Folder\result.txt".into(),
            size: 64,
            is_dir: false,
        });
        let json = SavedSearch::capture(&search).encode().unwrap();
        assert!(!json.contains("result.txt"));
        let restored = SavedSearch::decode(&json).unwrap();
        assert!(!restored.filters.tag_filter.tags_available(|id| *id == 4));
        let mut next = state();
        restored.restore(&mut next);
        assert_eq!(SavedSearch::capture(&next), SavedSearch::capture(&search));
        assert_eq!(next.created_after_text.len(), 10);
        assert_eq!(next.created_before_text.len(), 10);
        search.reset_advanced_filters();
        SavedSearch::capture(&search).restore(&mut next);
        assert!(next.active_filters().is_empty());
        assert!(next.created_after_text.is_empty() && next.created_before_text.is_empty());
    }

    #[test]
    fn saved_patterns_follow_the_engine_and_preserve_literal_spaces_in_regexes() {
        let mut search = state();
        search.query = " ".into();
        assert!(SavedSearch::capture(&search).encode().is_none());
        search.search_mode = SearchMode::Regex;
        let saved = SavedSearch::capture(&search);
        assert_eq!(SavedSearch::decode(&saved.encode().unwrap()), Some(saved));
        search.query = "[".into();
        let invalid = SavedSearch::capture(&search);
        assert!(invalid.encode().is_none());
        assert!(SavedSearch::decode(&serde_json::to_string(&invalid).unwrap()).is_none());
        search.search_mode = SearchMode::Text;
        assert!(SavedSearch::capture(&search).encode().is_some());
        search.engine = SearchEngine::Everything;
        search.query = "name\0other".into();
        assert!(SavedSearch::capture(&search).encode().is_none());
    }

    #[test]
    fn long_queries_require_a_direct_everything_search() {
        let mut search = state();
        search.query = "a".repeat(mtt_search_protocol::MAX_QUERY_TEXT_LEN + 1);
        assert!(SavedSearch::capture(&search).encode().is_none());
        search.engine = SearchEngine::Everything;
        search.tag_filter = GlobalSearchTagFilter::Any;
        assert!(SavedSearch::capture(&search).encode().is_none());
        search.tag_filter = GlobalSearchTagFilter::All;
        search.drive_filter = Some('D');
        assert!(SavedSearch::capture(&search).encode().is_some());
        search.search_mode = SearchMode::Regex;
        assert!(SavedSearch::capture(&search).encode().is_none());
        search.drive_filter = None;
        assert!(SavedSearch::capture(&search).encode().is_some());
    }

    #[test]
    fn malformed_or_unsafe_criteria_do_not_reach_the_filter_cache() {
        let mut search = state();
        assert!(SavedSearch::capture(&search).encode().is_none());
        search.query = "file".into();
        search.min_size_mb = Some(u64::MAX);
        let json = serde_json::to_string(&SavedSearch::capture(&search)).unwrap();
        assert!(SavedSearch::decode(&json).is_none());
        assert!(SavedSearch::decode("{}").is_none());
        search.min_size_mb = Some(20);
        search.max_size_mb = Some(10);
        assert!(SavedSearch::capture(&search).encode().is_none());
        search.reset_advanced_filters();
        search.created_after = Some(1_701_000_000);
        search.created_before = Some(1_700_000_000);
        assert!(SavedSearch::capture(&search).encode().is_none());
        search.reset_advanced_filters();
        for ids in [vec![], vec![1, 2, 1]] {
            search.tag_filter = GlobalSearchTagFilter::Selected(ids);
            assert!(SavedSearch::capture(&search).encode().is_none());
        }
    }
}
