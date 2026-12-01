use mtt_search_protocol::name_query::NameQuery;

use super::GlobalSearchState;

impl GlobalSearchState {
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
        self.cached_available_drives.clear();
        self.reset_sort_metadata_for_current_results();
        self.results_generation = self.results_generation.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use mtt_search_protocol::SearchResultItem;

    use super::GlobalSearchState;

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
}
