use std::collections::HashSet;

use mtt_search_protocol::SearchResultItem;

use crate::app::global_search_state::GlobalSearchState;
use crate::workers::global_search_worker::SearchCancellation;
use crate::workers::tagged_results_worker::normalize_search_path_key;

pub(super) fn current_search(
    search: &GlobalSearchState,
    query: &str,
    cancellation: &SearchCancellation,
) -> bool {
    query == search.query
        && !cancellation.is_cancelled()
        && cancellation.same_search(&search.search_cancellation)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ServicePage {
    FirstPage,
    NextPage,
}

impl ServicePage {
    /// A drive change can leave the query text and even the offset unchanged.
    /// The token belongs to the whole search, including its count and pages.
    pub(super) fn for_response(
        search: &GlobalSearchState,
        query: &str,
        cancellation: &SearchCancellation,
        offset: u32,
    ) -> Option<Self> {
        if !current_search(search, query, cancellation) {
            return None;
        }
        match offset {
            0 => Some(Self::FirstPage),
            n if n == search.service_results_loaded => Some(Self::NextPage),
            _ => None,
        }
    }
}

/// Keep the existing tagged suffix visible when paging or refreshing the same
/// query. Any tagged row now supplied by the service moves into the prefix.
pub(super) fn merge_service_results(
    search: &mut GlobalSearchState,
    items: Vec<SearchResultItem>,
    page: ServicePage,
) {
    if page == ServicePage::FirstPage {
        let prefix = search.service_results_prefix_len.min(search.results.len());
        search.results = search.results.split_off(prefix);
        search.service_results_prefix_len = 0;
        search.service_paths.clear();
        search.clear_result_selection();
    }
    search.update_result_tail(|search, tagged| {
        let seen = &mut search.service_paths;
        if seen.is_empty() {
            seen.extend(
                search
                    .results
                    .iter()
                    .map(|r| normalize_search_path_key(&r.full_path)),
            );
        }
        search.results.extend(
            items
                .into_iter()
                .filter(|item| seen.insert(normalize_search_path_key(&item.full_path))),
        );
        search.service_results_prefix_len = search.results.len();
        // Tagged rows are already unique. Only refill their budget if one
        // moved into the service results on this page.
        let tagged_len = tagged.len();
        search.results.extend(
            tagged
                .into_iter()
                .filter(|item| !seen.contains(&normalize_search_path_key(&item.full_path))),
        );
        if search.results.len() - search.service_results_prefix_len < tagged_len {
            search.tagged_results_cache_key = None;
        }
    });
}

/// A tag worker can finish after another page of indexed results arrives.
/// Its items are unique, but some may now be part of the prefix.
pub(super) fn replace_tagged_results(search: &mut GlobalSearchState, items: Vec<SearchResultItem>) {
    search.update_result_tail(|search, _| {
        if items.is_empty() {
            return;
        }
        let paths;
        let seen = if search.service_paths.is_empty() {
            paths = search
                .results
                .iter()
                .map(|row| normalize_search_path_key(&row.full_path))
                .collect::<HashSet<_>>();
            &paths
        } else {
            &search.service_paths
        };
        search.results.extend(
            items
                .into_iter()
                .filter(|item| !seen.contains(&normalize_search_path_key(&item.full_path))),
        );
    });
}

/// A parallel count describes the index at the time it was scanned. Once
/// the last page arrives the deduplicated list has the definitive count.
pub(super) fn apply_count(search: &mut GlobalSearchState, total: u32) {
    if search.loading || search.next_page.is_some() {
        search.total_matches = Some(u64::from(total).max(search.service_results_prefix_len as u64));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(name: &str) -> SearchResultItem {
        SearchResultItem {
            name: name.into(),
            full_path: format!(r"C:\Data\{name}"),
            is_dir: false,
            size: 0,
        }
    }

    #[test]
    fn continuation_requires_the_current_search_and_raw_offset() {
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.query = ".TS".into();
        search.service_results_loaded = 10_000;
        search.service_results_prefix_len = 9_999;
        let original = search.search_cancellation.clone();
        assert_eq!(
            ServicePage::for_response(&search, ".TS", &original, 10_000),
            Some(ServicePage::NextPage)
        );
        assert_eq!(
            ServicePage::for_response(&search, ".TS", &original, 9_999),
            None
        );
        search.drive_filter.set('D', true);
        search.invalidate_search();
        assert_eq!(
            ServicePage::for_response(&search, ".TS", &original, 10_000),
            None
        );
        assert_eq!(
            ServicePage::for_response(&search, ".TS", &search.search_cancellation, 0),
            Some(ServicePage::FirstPage)
        );
    }

    #[test]
    fn count_can_arrive_during_a_page_but_cannot_overwrite_the_finished_list() {
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.service_results_prefix_len = 10_000;
        search.loading = true;
        apply_count(&mut search, 45_551);
        assert_eq!(search.total_matches, Some(45_551));
        search.loading = false;
        search.total_matches = Some(45_550);
        apply_count(&mut search, 45_551);
        assert_eq!(search.total_matches, Some(45_550));
    }

    #[test]
    fn tagged_refresh_remaps_the_selection_and_drops_only_disappeared_files() {
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        merge_service_results(&mut search, vec![result("a.ts")], ServicePage::FirstPage);
        replace_tagged_results(&mut search, vec![result("b.ts"), result("c.ts")]);
        search.select_single_result(1);
        search.toggle_result_selection(2);
        replace_tagged_results(
            &mut search,
            vec![result("a.ts"), result("c.ts"), result("d.ts")],
        );
        assert_eq!(search.selected_indices, HashSet::from([1]));
        assert_eq!(search.selected_index, Some(1));
        assert_eq!(search.results[1].name, "c.ts");
    }

    #[test]
    fn first_page_suppresses_duplicate_paths_too() {
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        let mut alias = result("FILE.TS");
        alias.full_path = format!(r"\??\{}", alias.full_path);
        merge_service_results(
            &mut search,
            vec![result("file.ts"), alias],
            ServicePage::FirstPage,
        );
        assert_eq!(search.service_results_prefix_len, 1);
        assert_eq!(search.results.len(), 1);
    }

    #[test]
    fn paging_preserves_tagged_selection_anchor_rename_and_indexed_dates() {
        use crate::app::global_search_state::{GlobalSearchRenameState, RenameFocus};

        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.results = vec![result("a.ts"), result("b.ts"), result("c.ts")];
        search.service_results_prefix_len = 1;
        search.select_single_result(0);
        search.toggle_result_selection(1);
        search.toggle_result_selection(2);
        search.selection_anchor = Some(1);
        search.rename_state = Some(GlobalSearchRenameState {
            source_index: 2,
            path: search.results[2].full_path.clone(),
            original_name: "c.ts".into(),
            text: "edited.ts".into(),
            is_dir: false,
            focus: RenameFocus::Editing,
        });
        search.apply_created_metadata(&result("a.ts").full_path, Some(12));
        search.apply_created_metadata(&result("b.ts").full_path, Some(13));
        merge_service_results(
            &mut search,
            vec![result("C.TS"), result("new.ts")],
            ServicePage::NextPage,
        );
        assert_eq!(search.selected_indices, HashSet::from([0, 1, 3]));
        assert_eq!(search.selection_anchor, Some(3));
        assert_eq!(search.selected_index, Some(1));
        assert_eq!(search.rename_state.as_ref().unwrap().source_index, 1);
        assert_eq!(search.created_ts_for_index(0), Some(12));
        assert_ne!(search.created_ts_for_index(1), Some(13));
    }

    #[test]
    fn duplicate_paths_are_skipped_across_pages_and_reusable_in_a_new_search() {
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        for _ in 0..2 {
            merge_service_results(&mut search, vec![result("a.ts")], ServicePage::FirstPage);
            merge_service_results(&mut search, vec![result("b.ts")], ServicePage::NextPage);
            merge_service_results(
                &mut search,
                vec![result("A.TS"), result("b.ts"), result("c.ts")],
                ServicePage::NextPage,
            );
            assert_eq!(search.service_results_prefix_len, 3);
            assert_eq!(search.results[2].name, "c.ts");
        }
    }

    #[test]
    fn service_pages_keep_tagged_rows_without_showing_duplicates() {
        use crate::app::global_search_state::GlobalSearchTagFilter;
        use crate::workers::tagged_results_worker::TaggedResultsCacheKey;

        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.results = vec![
            result("indexed.txt"),
            result("tagged.txt"),
            result("both.txt"),
        ];
        search.service_results_prefix_len = 1;
        search.tagged_results_cache_key = Some(TaggedResultsCacheKey::new(
            &search,
            GlobalSearchTagFilter::Any,
            0,
        ));
        search.select_single_result(0);
        merge_service_results(
            &mut search,
            vec![result("indexed.txt")],
            ServicePage::NextPage,
        );
        assert!(search.tagged_results_cache_key.is_some());

        merge_service_results(&mut search, vec![result("both.txt")], ServicePage::NextPage);
        assert!(search.tagged_results_cache_key.is_none());
        assert_eq!(search.selected_index, Some(0));
        assert_eq!(search.results.len(), 3);
        assert_eq!(search.service_results_prefix_len, 2);
        assert_eq!(search.results[1].name, "both.txt");
        assert_eq!(search.results[2].name, "tagged.txt");

        merge_service_results(
            &mut search,
            vec![result("next.txt")],
            ServicePage::FirstPage,
        );
        assert_eq!(search.service_results_prefix_len, 1);
        assert_eq!(search.results[1].name, "tagged.txt");
    }
}
