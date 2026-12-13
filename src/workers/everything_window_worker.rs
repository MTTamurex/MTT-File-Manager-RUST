//! Reads pages of Everything results for the virtual result list. Only the
//! newest search matters: requests of older searches are dropped, and the
//! most recently requested page (the one on screen) is read first.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::infrastructure::everything_search::window::{Session, Window, WindowQuery};
use crate::infrastructure::everything_search::{batch_timeout, Interrupted};

use super::global_search_worker::FirstPageTrace;

/// Rows per page; a page is one Everything query.
pub(crate) const PAGE_ROWS: u32 = 200;
/// Longest wait for one page, beyond Everything's own search time.
const PAGE_GRACE: Duration = Duration::from_secs(2);

pub(crate) struct WindowRequest {
    pub(crate) generation: u64,
    pub(crate) query: Arc<WindowQuery>,
    pub(crate) page: u32,
    pub(crate) trace: Option<FirstPageTrace>,
}

pub(crate) struct WindowResponse {
    pub(crate) generation: u64,
    pub(crate) page: u32,
    pub(crate) result: Result<Window, Interrupted>,
    pub(crate) trace: Option<FirstPageTrace>,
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
                let mut pending = VecDeque::new();
                while let Some(request) = next_request(&requests, &newest, &mut pending) {
                    let generation = request.generation;
                    let stale = || newest.load(Ordering::Acquire) != generation;
                    if stale() {
                        continue;
                    }
                    if let Some(trace) = request.trace {
                        trace.stage("worker_started");
                    }
                    let deadline = Instant::now() + batch_timeout(request.query.mode) + PAGE_GRACE;
                    let result = session.fetch(
                        &request.query,
                        request.page.saturating_mul(PAGE_ROWS),
                        PAGE_ROWS,
                        deadline,
                        stale,
                    );
                    if stale() || matches!(result, Err(Interrupted::Cancelled)) {
                        continue;
                    }
                    if let Some(trace) = request.trace {
                        trace.stage(if result.is_ok() {
                            "page_ready"
                        } else {
                            "page_failed"
                        });
                    }
                    let response = WindowResponse {
                        generation,
                        page: request.page,
                        result,
                        trace: request.trace,
                    };
                    if responses.send(response).is_err() {
                        return;
                    }
                    ctx.request_repaint();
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

    #[cfg(test)]
    pub(crate) fn test_channels() -> (Self, Receiver<WindowRequest>, Sender<WindowResponse>) {
        let (sender, requests) = mpsc::channel();
        let (responses, receiver) = mpsc::channel();
        (
            Self {
                sender,
                receiver,
                latest: Arc::default(),
            },
            requests,
            responses,
        )
    }
}

/// Checks for newer pages before continuing the backlog from the previous page.
fn next_request(
    inbox: &Receiver<WindowRequest>,
    latest: &AtomicU64,
    pending: &mut VecDeque<WindowRequest>,
) -> Option<WindowRequest> {
    loop {
        let incoming = if pending.is_empty() {
            Some(inbox.recv().ok()?)
        } else {
            inbox.try_recv().ok()
        };
        if let Some(first) = incoming {
            for request in latest_first(first, inbox.try_iter(), latest)
                .into_iter()
                .rev()
            {
                pending.push_front(request);
            }
        }
        if let Some(request) = pending.pop_front() {
            return Some(request);
        }
    }
}

/// Every queued request of the newest search, most recent first, once each.
fn latest_first(
    first: WindowRequest,
    queued: impl IntoIterator<Item = WindowRequest>,
    latest: &AtomicU64,
) -> Vec<WindowRequest> {
    let mut requests: Vec<_> = std::iter::once(first).chain(queued).collect();
    // The UI publishes a generation before enqueuing its request. Read
    // the generation after draining so a newly queued search is not lost.
    let generation = latest.load(Ordering::Acquire);
    requests.reverse();
    let mut pages = HashSet::new();
    requests.retain(|request| request.generation == generation && pages.insert(request.page));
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
            trace: None,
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
        let pages: Vec<_> = latest_first(first, queued.try_iter(), &latest)
            .iter()
            .map(|request| request.page)
            .collect();
        assert_eq!(pages, [9, 0, 5]);
    }

    #[test]
    fn a_search_enqueued_during_the_drain_keeps_its_first_page() {
        let latest = AtomicU64::new(1);
        let queued = std::iter::once_with(|| {
            latest.store(2, Ordering::Release);
            request(2, 0)
        });

        let requests = latest_first(request(1, 0), queued, &latest);

        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].generation, 2);
        assert_eq!(requests[0].page, 0);
    }

    #[test]
    fn a_page_requested_while_reading_takes_priority_over_the_backlog() {
        let (sender, inbox) = mpsc::channel();
        let latest = AtomicU64::new(1);
        let mut pending = VecDeque::new();
        for page in [1, 2, 3] {
            sender.send(request(1, page)).unwrap();
        }
        assert_eq!(next_request(&inbox, &latest, &mut pending).unwrap().page, 3);

        sender.send(request(1, 9)).unwrap();

        assert_eq!(next_request(&inbox, &latest, &mut pending).unwrap().page, 9);
        assert_eq!(next_request(&inbox, &latest, &mut pending).unwrap().page, 2);
        assert_eq!(next_request(&inbox, &latest, &mut pending).unwrap().page, 1);
    }
}
