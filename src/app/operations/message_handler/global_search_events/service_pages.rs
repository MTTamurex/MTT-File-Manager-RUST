use std::collections::HashSet;

use mtt_search_protocol::SearchResultItem;

use crate::app::global_search_state::GlobalSearchState;
use crate::workers::tagged_results_worker::normalize_search_path_key;

#[derive(Clone, Copy)]
pub(super) enum ServicePage {
    FirstPage,
    NextPage,
}

/// Keep the existing tagged suffix visible when paging or refreshing the same
/// query. Any tagged row now supplied by the service moves into the prefix.
pub(super) fn merge_service_results(
    search: &mut GlobalSearchState,
    items: Vec<SearchResultItem>,
    page: ServicePage,
) {
    let prefix_len = search.service_results_prefix_len.min(search.results.len());
    let tagged = search.results.split_off(prefix_len);
    if !tagged.is_empty() {
        search.retain_valid_result_selection();
        if matches!(page, ServicePage::NextPage) {
            search.reset_sort_metadata_for_current_results();
        }
    }
    if matches!(page, ServicePage::NextPage) {
        append_unique_results(&mut search.results, items);
    } else {
        search.results = items;
    }
    search.service_results_prefix_len = search.results.len();
    append_unique_results(&mut search.results, tagged);
}

pub(super) fn append_unique_results(
    target: &mut Vec<SearchResultItem>,
    extra: Vec<SearchResultItem>,
) {
    if extra.is_empty() {
        return;
    }

    let mut seen = HashSet::with_capacity((target.len() + extra.len()).min(2048));
    for item in target.iter() {
        seen.insert(normalize_search_path_key(&item.full_path));
    }

    for item in extra {
        let key = normalize_search_path_key(&item.full_path);
        if seen.insert(key) {
            target.push(item);
        }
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
    fn service_pages_keep_tagged_rows_without_showing_duplicates() {
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.results = vec![
            result("indexed.txt"),
            result("tagged.txt"),
            result("both.txt"),
        ];
        search.service_results_prefix_len = 1;

        merge_service_results(&mut search, vec![result("both.txt")], ServicePage::NextPage);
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
