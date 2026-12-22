//! The virtual result list of the Everything engine: Everything holds the
//! results; the app keeps only the pages on screen (and the selected rows),
//! so a search shows its full count at once and any row loads on demand.

use std::collections::HashSet;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::sync::Arc;

use eframe::egui;
use lru::LruCache;
use mtt_search_protocol::SearchResultItem;
use rustc_hash::FxHashMap;

use crate::infrastructure::everything_search::window::{WindowQuery, WindowRow};
use crate::infrastructure::everything_search::Interrupted;
use crate::workers::everything_window_worker::{WindowClient, WindowRequest, PAGE_ROWS};
use crate::workers::global_search_worker::FirstPageTrace;

mod responses;

/// About 50,000 rows: many screens in both directions.
const CACHED_PAGES: usize = 256;

#[derive(Clone)]
pub(crate) struct ViewRow {
    pub(crate) item: SearchResultItem,
    pub(crate) created: Option<u64>,
    pub(crate) modified: Option<u64>,
}

impl From<WindowRow> for ViewRow {
    fn from(row: WindowRow) -> Self {
        Self {
            item: row.item,
            created: row.created,
            modified: row.modified,
        }
    }
}

/// What a poll learned about the current search.
pub(crate) enum ViewEvent {
    /// Everything answered; `total` rows exist.
    Answered {
        total: u32,
        trace: Option<FirstPageTrace>,
    },
    Failed(Interrupted),
    WorkerStopped,
}

pub(crate) struct EverythingView {
    client: Option<WindowClient>,
    query: Option<Arc<WindowQuery>>,
    generation: u64,
    /// The search whose pages and total are shown. Until the current search
    /// answers, the previous one stays on screen instead of an empty list.
    shown_generation: u64,
    total: Option<u32>,
    pages: LruCache<u32, Arc<[ViewRow]>>,
    requested: HashSet<u32>,
    failed_pages: HashSet<u32>,
    /// Selected rows, kept when their page leaves the cache.
    pinned: FxHashMap<usize, ViewRow>,
}

impl Default for EverythingView {
    fn default() -> Self {
        Self {
            client: None,
            query: None,
            generation: 0,
            shown_generation: 0,
            total: None,
            pages: LruCache::new(NonZeroUsize::new(CACHED_PAGES).expect("non-zero capacity")),
            requested: HashSet::new(),
            failed_pages: HashSet::new(),
            pinned: FxHashMap::default(),
        }
    }
}

impl EverythingView {
    #[cfg(test)]
    pub(crate) fn with_test_client(client: WindowClient) -> Self {
        Self {
            client: Some(client),
            ..Self::default()
        }
    }

    pub(crate) fn is_active(&self) -> bool {
        self.query.is_some()
    }

    pub(crate) fn query(&self) -> Option<&WindowQuery> {
        self.query.as_deref()
    }

    /// Rows of the search on screen, once Everything has answered.
    pub(crate) fn total(&self) -> Option<u32> {
        self.total
    }

    /// The current search has not answered yet.
    pub(crate) fn waiting(&self) -> bool {
        self.is_active() && self.shown_generation != self.generation
    }

    /// Starts a search; its first page is requested right away. Returns
    /// false when the reading thread cannot accept the request.
    pub(crate) fn start(
        &mut self,
        query: WindowQuery,
        ctx: &egui::Context,
        trace: Option<FirstPageTrace>,
    ) -> bool {
        self.generation = self.generation.wrapping_add(1);
        if let Some(client) = &self.client {
            client.begin(self.generation);
        }
        self.query = Some(Arc::new(query));
        self.requested.clear();
        self.failed_pages.clear();
        if self.request_page(0, trace, ctx) {
            return true;
        }
        self.stop();
        self.client = None;
        false
    }

    pub(crate) fn stop(&mut self) {
        if let Some(client) = &self.client {
            // No page of any search is wanted any more.
            self.generation = self.generation.wrapping_add(1);
            client.begin(self.generation);
        }
        self.query = None;
        self.total = None;
        self.shown_generation = self.generation;
        self.pages.clear();
        self.requested.clear();
        self.failed_pages.clear();
        self.pinned.clear();
    }

    /// The row at `index`, if its page is loaded or the row is pinned.
    pub(crate) fn row(&self, index: usize) -> Option<&ViewRow> {
        let page = u32::try_from(index / PAGE_ROWS as usize).ok()?;
        self.pages
            .peek(&page)
            .and_then(|rows| rows.get(index % PAGE_ROWS as usize))
            .or_else(|| self.pinned.get(&index))
    }

    /// Asks for every page of `rows` that is not loaded yet, and keeps the
    /// loaded ones from leaving the cache first.
    pub(crate) fn request_rows(&mut self, rows: Range<usize>, ctx: &egui::Context) {
        if rows.is_empty() || self.waiting() {
            return;
        }
        let first = rows.start / PAGE_ROWS as usize;
        let last = (rows.end - 1) / PAGE_ROWS as usize;
        for page in first..=last {
            let Ok(page) = u32::try_from(page) else {
                break;
            };
            if self.pages.get(&page).is_none() {
                self.request_page(page, None, ctx);
            }
        }
    }

    /// Asks for the pages of every row in `indices` that is not at hand.
    pub(crate) fn request_indices(
        &mut self,
        indices: impl IntoIterator<Item = usize>,
        ctx: &egui::Context,
    ) {
        if self.waiting() {
            return;
        }
        let missing: HashSet<u32> = indices
            .into_iter()
            .filter(|&index| self.row(index).is_none())
            .filter_map(|index| u32::try_from(index / PAGE_ROWS as usize).ok())
            .collect();
        for page in missing {
            self.request_page(page, None, ctx);
        }
    }

    fn request_page(
        &mut self,
        page: u32,
        trace: Option<FirstPageTrace>,
        ctx: &egui::Context,
    ) -> bool {
        let Some(query) = &self.query else {
            return false;
        };
        if !self.requested.insert(page) {
            return true;
        }
        let client = match &mut self.client {
            Some(client) => client,
            slot => {
                let Some(client) = WindowClient::spawn(ctx) else {
                    return false;
                };
                client.begin(self.generation);
                slot.insert(client)
            }
        };
        client.request(WindowRequest {
            generation: self.generation,
            query: query.clone(),
            page,
            trace,
        })
    }

    /// Keeps the rows at `indices` (the selection) while it lasts.
    pub(crate) fn pin(&mut self, indices: impl IntoIterator<Item = usize>) {
        let wanted: HashSet<usize> = indices.into_iter().collect();
        self.pinned.retain(|index, _| wanted.contains(index));
        for index in wanted {
            if self.pinned.contains_key(&index) {
                continue;
            }
            if let Some(row) = self.row(index).cloned() {
                self.pinned.insert(index, row);
            }
        }
    }

    /// The row showing `path`, among the pinned and loaded rows.
    pub(crate) fn position_of(&self, path: &std::path::Path) -> Option<usize> {
        let matches = |row: &ViewRow| std::path::Path::new(&row.item.full_path) == path;
        self.pinned
            .iter()
            .find(|(_, row)| matches(row))
            .map(|(index, _)| *index)
            .or_else(|| {
                self.loaded_rows()
                    .find(|(_, row)| matches(row))
                    .map(|(index, _)| index)
            })
    }

    /// Every row at hand, pinned or loaded, in no particular order.
    pub(crate) fn rows_at_hand(&self) -> impl Iterator<Item = &ViewRow> {
        self.pinned
            .values()
            .chain(self.loaded_rows().map(|(_, row)| row))
    }

    /// Loaded rows, for actions that need every row at hand.
    pub(crate) fn loaded_rows(&self) -> impl Iterator<Item = (usize, &ViewRow)> {
        let page_rows = PAGE_ROWS as usize;
        self.pages.iter().flat_map(move |(page, rows)| {
            let start = *page as usize * page_rows;
            rows.iter()
                .enumerate()
                .map(move |(offset, row)| (start + offset, row))
        })
    }
}

/// An answered virtual list of `total` rows with `loaded` rows at hand.
#[cfg(test)]
pub(crate) fn test_view(total: u32, loaded: Range<usize>) -> EverythingView {
    use crate::infrastructure::everything_search::protocol::Sort;
    let mut view = EverythingView {
        query: Some(Arc::new(WindowQuery {
            text: "file".into(),
            mode: mtt_search_protocol::search_pattern::SearchMode::Text,
            filter: Default::default(),
            created: (None, None),
            sort: Sort::NameAscending,
        })),
        total: Some(total),
        ..EverythingView::default()
    };
    for index in loaded {
        let page = (index / PAGE_ROWS as usize) as u32;
        let mut rows = view
            .pages
            .pop(&page)
            .map(|rows| rows.to_vec())
            .unwrap_or_default();
        while rows.len() <= index % PAGE_ROWS as usize {
            let n = rows.len();
            rows.push(ViewRow {
                item: SearchResultItem {
                    name: format!("file-{n}.txt"),
                    full_path: format!(r"C:\Data\file-{page}-{n}.txt"),
                    is_dir: false,
                    size: 0,
                },
                created: None,
                modified: None,
            });
        }
        view.pages.put(page, rows.into());
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str) -> ViewRow {
        ViewRow {
            item: SearchResultItem {
                name: name.into(),
                full_path: format!(r"C:\Data\{name}"),
                is_dir: false,
                size: 0,
            },
            created: None,
            modified: Some(1),
        }
    }

    fn view_with_pages(pages: &[(u32, usize)]) -> EverythingView {
        let mut view = EverythingView::default();
        for &(page, len) in pages {
            let rows: Arc<[ViewRow]> = (0..len).map(|i| row(&format!("{page}-{i}"))).collect();
            view.pages.put(page, rows);
        }
        view
    }

    #[test]
    fn rows_map_to_their_page_and_offset() {
        let view = view_with_pages(&[(0, PAGE_ROWS as usize), (3, 5)]);
        assert_eq!(view.row(7).unwrap().item.name, "0-7");
        let index = 3 * PAGE_ROWS as usize + 4;
        assert_eq!(view.row(index).unwrap().item.name, "3-4");
        assert!(view.row(index + 1).is_none());
        assert!(view.row(PAGE_ROWS as usize).is_none());
    }

    #[test]
    fn pinned_rows_outlive_their_page() {
        let mut view = view_with_pages(&[(0, 10)]);
        view.pin([2, 3, 500]);
        view.pages.clear();
        assert_eq!(view.row(2).unwrap().item.name, "0-2");
        assert!(view.row(500).is_none());
        view.pin([3]);
        assert!(view.row(2).is_none());
        assert!(view.row(3).is_some());
    }

    #[test]
    fn loaded_rows_carry_their_list_position() {
        let view = view_with_pages(&[(2, 2)]);
        let mut indices: Vec<_> = view.loaded_rows().map(|(index, _)| index).collect();
        indices.sort_unstable();
        let start = 2 * PAGE_ROWS as usize;
        assert_eq!(indices, [start, start + 1]);
    }

    #[test]
    fn an_inactive_view_waits_for_nothing() {
        let view = EverythingView::default();
        assert!(!view.is_active() && !view.waiting());
        assert!(view.total().is_none());
    }

    #[test]
    fn a_closed_worker_queue_does_not_leave_a_search_waiting() {
        let mut view = test_view(1, 0..1);
        let (client, _, _) = WindowClient::test_channels();
        view.client = Some(client);
        let query = view.query().unwrap().clone();

        assert!(!view.start(query, &egui::Context::default(), None));
        assert!(!view.is_active() && !view.waiting());
        assert!(view.client.is_none() && view.requested.is_empty());
    }
}
