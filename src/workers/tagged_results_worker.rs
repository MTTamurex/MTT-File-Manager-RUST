use crate::app::global_search_state::{DriveFilter, GlobalSearchState, GlobalSearchTagFilter};
use crate::ui::global_search_overlay::filters::extract_drive_letter;
use mtt_search_protocol::search_pattern::{NameMatcher, SearchMode, SearchPattern};
use mtt_search_protocol::SearchResultItem;
use rustc_hash::FxHashMap;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

mod regex_filters;
use regex_filters::RegexFilters;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaggedResultsCacheKey {
    query: String,
    pub(crate) tag_filter: GlobalSearchTagFilter,
    tag_assignments_epoch: u64,
    mode: SearchMode,
    drives: DriveFilter,
    regex_filters: Option<RegexFilters>,
}

impl TaggedResultsCacheKey {
    pub(crate) fn new(
        search: &GlobalSearchState,
        tag_filter: GlobalSearchTagFilter,
        tag_assignments_epoch: u64,
    ) -> Self {
        Self {
            query: search.query.clone(),
            tag_filter,
            tag_assignments_epoch,
            mode: search.search_mode,
            drives: search.drive_filter,
            regex_filters: (search.search_mode == SearchMode::Regex)
                .then(|| RegexFilters::from_search(search)),
        }
    }
}

pub struct TaggedResultsRequest {
    pub request_id: u64,
    pub cache_key: TaggedResultsCacheKey,
    pub tag_assignments: Arc<FxHashMap<PathBuf, Vec<i64>>>,
    pub excluded_paths: HashSet<String>,
    pub limit: usize,
}

pub struct TaggedResultsResponse {
    pub request_id: u64,
    pub cache_key: TaggedResultsCacheKey,
    pub items: Vec<SearchResultItem>,
    pub limit_reached: bool,
    pub regex_match_failed: bool,
}

pub fn spawn_tagged_results_worker(
    ctx: eframe::egui::Context,
) -> std::io::Result<(
    Sender<TaggedResultsRequest>,
    Receiver<TaggedResultsResponse>,
    Arc<AtomicU64>,
)> {
    let (request_tx, request_rx) = mpsc::channel::<TaggedResultsRequest>();
    let (response_tx, response_rx) = mpsc::channel::<TaggedResultsResponse>();
    let active_request_id = Arc::new(AtomicU64::new(0));
    let worker_active_request_id = active_request_id.clone();

    std::thread::Builder::new()
        .name("tagged-results-worker".to_string())
        .spawn(move || {
            while let Ok(mut request) = request_rx.recv() {
                while let Ok(newer_request) = request_rx.try_recv() {
                    request = newer_request;
                }

                let Some(response) = build_tagged_results(request, &worker_active_request_id)
                else {
                    continue;
                };
                if response_tx.send(response).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        })?;

    Ok((request_tx, response_rx, active_request_id))
}

fn build_tagged_results(
    request: TaggedResultsRequest,
    active_request_id: &AtomicU64,
) -> Option<TaggedResultsResponse> {
    let request_id = request.request_id;
    scan_tagged_results(request, || {
        active_request_id.load(Ordering::Relaxed) != request_id
    })
}

pub(super) fn supplement_everything_text(
    query: &str,
    tags: &crate::infrastructure::everything_search::TagFilter,
    filter: crate::app::global_search_state::service_filter::ServiceFilterSpec,
    paths: HashSet<String>,
    limit: usize,
    cancelled: impl Fn() -> bool,
) -> Option<Vec<SearchResultItem>> {
    scan_tagged_results(
        TaggedResultsRequest {
            request_id: 0,
            cache_key: TaggedResultsCacheKey {
                query: query.into(),
                tag_filter: tags.selection.clone(),
                tag_assignments_epoch: tags.epoch,
                mode: SearchMode::Text,
                drives: filter.drives,
                regex_filters: Some(RegexFilters::from_service_filter(filter)),
            },
            tag_assignments: tags.paths.clone(),
            excluded_paths: paths,
            limit,
        },
        cancelled,
    )
    .map(|response| response.items)
}

fn scan_tagged_results(
    request: TaggedResultsRequest,
    cancelled: impl Fn() -> bool,
) -> Option<TaggedResultsResponse> {
    if cancelled() {
        return None;
    }

    let pattern = SearchPattern {
        text: &request.cache_key.query,
        mode: request.cache_key.mode,
    };
    let regex_filters = request
        .cache_key
        .regex_filters
        .map(|filters| (filters, filters.file_filter()));
    let mut matcher = if pattern.is_empty() && pattern.mode == SearchMode::Text {
        None
    } else {
        match pattern.compile() {
            Ok(matcher) => Some(matcher),
            Err(_) => {
                return Some(TaggedResultsResponse {
                    request_id: request.request_id,
                    cache_key: request.cache_key,
                    items: Vec::new(),
                    limit_reached: false,
                    regex_match_failed: false,
                });
            }
        }
    };
    let mut seen_paths = request.excluded_paths;
    let mut items = Vec::new();

    for (path, tag_ids) in request.tag_assignments.iter() {
        if cancelled() {
            return None;
        }
        if items.len() >= request.limit {
            break;
        }
        if !tag_filter_matches_ids(&request.cache_key.tag_filter, tag_ids) {
            continue;
        }
        // Out-of-scope tags must not consume the supplement's result budget.
        let drives = request.cache_key.drives;
        if !drives.is_all()
            && !extract_drive_letter(&path.to_string_lossy()).is_some_and(|d| drives.contains(d))
        {
            continue;
        }
        let name_matches = matcher
            .as_mut()
            .map_or(Ok(true), |matcher| path_name_matches_query(path, matcher));
        if name_matches == Ok(false) {
            continue;
        }

        let path_text = path.to_string_lossy().into_owned();
        if !seen_paths.insert(normalize_search_path_key(&path_text)) {
            continue;
        }

        let Ok(metadata) = std::fs::metadata(path) else {
            continue;
        };
        if cancelled() {
            return None;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let size = if metadata.is_file() {
            metadata.len()
        } else {
            0
        };
        if let Some((filters, file_filter)) = &regex_filters {
            if !filters.accepts_metadata(file_filter, name, size, &metadata) {
                continue;
            }
        }
        if name_matches.is_err() {
            return Some(TaggedResultsResponse {
                request_id: request.request_id,
                cache_key: request.cache_key,
                items: Vec::new(),
                limit_reached: false,
                regex_match_failed: true,
            });
        }
        items.push(SearchResultItem {
            name: name.to_owned(),
            full_path: path_text,
            is_dir: metadata.is_dir(),
            size,
        });
    }

    let limit_reached = items.len() >= request.limit;
    Some(TaggedResultsResponse {
        request_id: request.request_id,
        cache_key: request.cache_key,
        items,
        limit_reached,
        regex_match_failed: false,
    })
}

pub(crate) fn tag_filter_matches_ids(tag_filter: &GlobalSearchTagFilter, tag_ids: &[i64]) -> bool {
    match tag_filter {
        GlobalSearchTagFilter::All => true,
        GlobalSearchTagFilter::Any => !tag_ids.is_empty(),
        GlobalSearchTagFilter::Selected(required_ids) => required_ids
            .iter()
            .any(|required_id| tag_ids.contains(required_id)),
    }
}

pub(crate) fn path_name_matches_query(
    path: &Path,
    matcher: &mut NameMatcher,
) -> Result<bool, &'static str> {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return Ok(false);
    };
    matcher.matches(name)
}

pub(crate) fn normalize_search_path_key(path: &str) -> String {
    crate::domain::file_tag::normalize_tag_path_key(Path::new(path))
}

#[cfg(test)]
mod tests {
    use super::{
        build_tagged_results, normalize_search_path_key, TaggedResultsCacheKey,
        TaggedResultsRequest,
    };
    use crate::app::global_search_state::GlobalSearchTagFilter;
    use mtt_search_protocol::search_pattern::SearchMode;
    use rustc_hash::FxHashMap;
    use std::collections::HashSet;
    use std::sync::atomic::AtomicU64;
    use std::sync::Arc;

    fn cache_key(
        query: &str,
        tag_filter: GlobalSearchTagFilter,
        mode: SearchMode,
    ) -> TaggedResultsCacheKey {
        TaggedResultsCacheKey {
            query: query.into(),
            tag_filter,
            tag_assignments_epoch: 0,
            mode,
            drives: Default::default(),
            regex_filters: None,
        }
    }

    #[test]
    fn tagged_results_support_masks_alternatives_and_blank_queries() {
        let temp = tempfile::tempdir().unwrap();
        let mut assignments = FxHashMap::default();
        for name in ["file.EXE", "file.com", "file.exe.bak"] {
            let path = temp.path().join(name);
            std::fs::write(&path, b"test").unwrap();
            assignments.insert(path, vec![5]);
        }
        let assignments = Arc::new(assignments);
        for (mode, query, expected) in [
            (SearchMode::Text, "*.exe;*.com", 2),
            (SearchMode::Text, "*.exe;file*", 3),
            (SearchMode::Text, "", 3),
            (SearchMode::Text, "; ;", 0),
            (SearchMode::Regex, r"(?<=^file\.)(exe|com)$", 2),
        ] {
            let response = build_tagged_results(
                TaggedResultsRequest {
                    request_id: 1,
                    cache_key: cache_key(query, GlobalSearchTagFilter::Selected(vec![5]), mode),
                    tag_assignments: assignments.clone(),
                    excluded_paths: HashSet::new(),
                    limit: 10,
                },
                &AtomicU64::new(1),
            )
            .unwrap();
            assert_eq!(response.items.len(), expected, "{query}");
        }
    }

    #[test]
    fn builds_existing_tagged_results_and_skips_missing_paths() {
        let temp = tempfile::tempdir().unwrap();
        let matching = temp.path().join("Emma Notes.txt");
        std::fs::write(&matching, b"hello").unwrap();
        let missing = temp.path().join("Emma Missing.txt");
        let assignments = Arc::new(FxHashMap::from_iter([
            (matching.clone(), vec![5]),
            (missing, vec![5]),
        ]));
        let active = AtomicU64::new(1);

        let response = build_tagged_results(
            TaggedResultsRequest {
                request_id: 1,
                cache_key: cache_key(
                    "emma txt",
                    GlobalSearchTagFilter::Selected(vec![5]),
                    SearchMode::Text,
                ),
                tag_assignments: assignments,
                excluded_paths: HashSet::new(),
                limit: 10,
            },
            &active,
        )
        .unwrap();

        assert_eq!(response.items.len(), 1);
        assert_eq!(response.items[0].name, "Emma Notes.txt");
        assert_eq!(response.items[0].size, 5);
    }

    #[test]
    fn cancelled_request_produces_no_response() {
        let active = AtomicU64::new(2);
        let response = build_tagged_results(
            TaggedResultsRequest {
                request_id: 1,
                cache_key: cache_key("file", GlobalSearchTagFilter::Any, SearchMode::Text),
                tag_assignments: Arc::new(FxHashMap::default()),
                excluded_paths: HashSet::new(),
                limit: 10,
            },
            &active,
        );

        assert!(response.is_none());
    }

    #[test]
    fn normalizes_verbatim_case_and_separators() {
        assert_eq!(
            normalize_search_path_key(r"\\?\C:\Docs\Emma.txt"),
            normalize_search_path_key(r"c:/docs/emma.txt")
        );
    }
}
