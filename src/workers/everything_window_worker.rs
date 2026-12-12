//! Reads pages of Everything results for the virtual result list. Only the
//! newest search matters: requests of older searches are dropped, and the
//! most recently requested page (the one on screen) is read first.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::infrastructure::everything_search::window::{Session, Window, WindowQuery};
use crate::infrastructure::everything_search::{batch_timeout, Interrupted};

/// Rows per page; a page is one Everything query.
pub(crate) const PAGE_ROWS: u32 = 200;
/// Longest wait for one page, beyond Everything's own search time.
const PAGE_GRACE: Duration = Duration::from_secs(2);

pub(crate) struct WindowRequest {
    pub(crate) generation: u64,
    pub(crate) query: Arc<WindowQuery>,
    pub(crate) page: u32,
}

pub(crate) struct WindowResponse {
    pub(crate) generation: u64,
    pub(crate) page: u32,
    pub(crate) result: Result<Window, Interrupted>,
}

pub(crate) struct WindowClient {
    sender: Sender<WindowRequest>,
    pub(crate) receiver: Receiver<WindowResponse>,
    latest: Arc<AtomicU64>,
}

impl WindowClient {
    pub(crate) fn spawn(ctx: &egui::Context) -> Option<Self> {
        let (sender, requests) = mpsc::channel::<WindowRequest>();
        let (responses, receiver) = mpsc::channel();
        let latest = Arc::new(AtomicU64::new(0));
        let newest = latest.clone();
        let ctx = ctx.clone();
        crate::infrastructure::threading::spawn_named(
            "global-search-everything-window",
            move || {
                let mut session = Session::default();
                while let Ok(first) = requests.recv() {
                    for request in latest_first(first, &requests, &newest) {
                        let generation = request.generation;
                        let stale = || newest.load(Ordering::Acquire) != generation;
                        if stale() {
                            continue;
                        }
                        let deadline =
                            Instant::now() + batch_timeout(request.query.mode) + PAGE_GRACE;
                        let result = session.fetch(
                            &request.query,
                            request.page.saturating_mul(PAGE_ROWS),
                            PAGE_ROWS,
                            deadline,
                            stale,
                        );
                        if matches!(result, Err(Interrupted::Cancelled)) {
                            continue;
                        }
                        let response = WindowResponse {
                            generation,
                            page: request.page,
                            result,
                        };
                        if responses.send(response).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                    }
                }
            },
        )
        .ok()?;
        Some(Self {
            sender,
            receiver,
            latest,
        })
    }

    /// Marks `generation` as the only search whose pages are still wanted.
    pub(crate) fn begin(&self, generation: u64) {
        self.latest.store(generation, Ordering::Release);
    }

    pub(crate) fn request(&self, request: WindowRequest) -> bool {
        self.sender.send(request).is_ok()
    }
}

/// Every queued request of the newest search, most recent first, once each.
fn latest_first(
    first: WindowRequest,
    queued: &Receiver<WindowRequest>,
    latest: &AtomicU64,
) -> Vec<WindowRequest> {
    let generation = latest.load(Ordering::Acquire);
    let mut requests: Vec<_> = std::iter::once(first)
        .chain(queued.try_iter())
        .filter(|request| request.generation == generation)
        .collect();
    requests.reverse();
    let mut pages = HashSet::new();
    requests.retain(|request| pages.insert(request.page));
    requests
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::everything_search::protocol::Sort;
    use mtt_search_protocol::search_pattern::SearchMode;

    fn request(generation: u64, page: u32) -> WindowRequest {
        WindowRequest {
            generation,
            query: Arc::new(WindowQuery {
                text: "file".into(),
                mode: SearchMode::Text,
                filter: Default::default(),
                created: (None, None),
                sort: Sort::NameAscending,
            }),
            page,
        }
    }

    #[test]
    fn only_the_newest_search_is_read_and_the_last_request_first() {
        let (sender, queued) = mpsc::channel();
        for (generation, page) in [(1, 0), (2, 0), (2, 5), (2, 0), (2, 9)] {
            sender.send(request(generation, page)).unwrap();
        }
        let latest = AtomicU64::new(2);
        let first = queued.recv().unwrap();
        let pages: Vec<_> = latest_first(first, &queued, &latest)
            .iter()
            .map(|request| request.page)
            .collect();
        assert_eq!(pages, [9, 0, 5]);
    }
}
