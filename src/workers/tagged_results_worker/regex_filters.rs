use std::fs::Metadata;
use std::path::Path;
use std::time::UNIX_EPOCH;

use mtt_search_protocol::SearchFilter;

use crate::app::global_search_state::service_filter::{item_matches, ServiceFilterSpec};
use crate::app::global_search_state::GlobalSearchState;
use crate::ui::global_search_overlay::filters::{created_date_matches, extract_drive_letter};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RegexFilters {
    service: ServiceFilterSpec,
    created_after: Option<u64>,
    created_before: Option<u64>,
}

impl RegexFilters {
    pub(super) fn from_search(search: &GlobalSearchState) -> Self {
        Self {
            service: search.service_filter(),
            created_after: search.created_after,
            created_before: search.created_before,
        }
    }

    pub(super) fn from_service_filter(service: ServiceFilterSpec) -> Self {
        Self {
            service,
            created_after: service.created.0,
            created_before: service.created.1,
        }
    }

    pub(super) fn file_filter(self) -> SearchFilter {
        self.service.to_protocol()
    }

    pub(super) fn accepts_drive(self, path: &Path) -> bool {
        self.service.drive.is_none_or(|drive| {
            extract_drive_letter(&path.to_string_lossy()) == Some(drive.to_ascii_uppercase())
        })
    }

    pub(super) fn accepts_metadata(
        self,
        filter: &SearchFilter,
        name: &str,
        size: u64,
        metadata: &Metadata,
    ) -> bool {
        if !item_matches(filter, name, metadata.is_dir(), size) {
            return false;
        }
        if self.created_after.is_none() && self.created_before.is_none() {
            return true;
        }
        metadata
            .created()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .is_some_and(|age| {
                created_date_matches(age.as_secs(), self.created_after, self.created_before)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{build_tagged_results, TaggedResultsCacheKey, TaggedResultsRequest};
    use super::*;
    use crate::app::global_search_state::{GlobalSearchCategory, GlobalSearchTagFilter};
    use mtt_search_protocol::search_pattern::SearchMode;
    use std::sync::atomic::AtomicU64;
    use std::sync::Arc;

    #[test]
    fn excluded_tagged_files_cannot_fail_a_regex_search() {
        let temp = tempfile::tempdir().unwrap();
        let matching = temp.path().join("aa1.txt");
        std::fs::File::create(&matching)
            .unwrap()
            .set_len(1_048_576)
            .unwrap();
        let expensive = temp.path().join(format!("{}x.bin", "a".repeat(64)));
        std::fs::write(&expensive, b"file").unwrap();
        let assignments = Arc::new(rustc_hash::FxHashMap::from_iter([
            (matching, vec![1]),
            (expensive, vec![1]),
        ]));

        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.query = r"(*NO_START_OPT)^(a+)+\d".into();
        search.search_mode = SearchMode::Regex;
        let scan = |search: &GlobalSearchState| {
            build_tagged_results(
                TaggedResultsRequest {
                    request_id: 1,
                    cache_key: TaggedResultsCacheKey::new(search, GlobalSearchTagFilter::Any, 0),
                    tag_assignments: assignments.clone(),
                    excluded_paths: Default::default(),
                    limit: 10,
                },
                &AtomicU64::new(1),
            )
            .unwrap()
        };

        let unfiltered = scan(&search);
        assert!(unfiltered.regex_match_failed);

        search.category = GlobalSearchCategory::Documents;
        let by_category = scan(&search);
        assert_ne!(by_category.cache_key, unfiltered.cache_key);
        assert!(!by_category.regex_match_failed);
        assert_eq!(by_category.items.len(), 1);

        search.category = GlobalSearchCategory::All;
        search.min_size_mb = Some(1);
        let by_size = scan(&search);
        assert!(!by_size.regex_match_failed);
        assert_eq!(by_size.items.len(), 1);

        search.min_size_mb = None;
        search.created_before = Some(0);
        let by_date = scan(&search);
        assert!(!by_date.regex_match_failed);
        assert!(by_date.items.is_empty());
    }
}
