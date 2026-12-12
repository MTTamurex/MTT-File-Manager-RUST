use std::collections::HashSet;
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mtt_search_protocol::search_pattern::{SearchMode, SearchPattern};

use super::super::{SearchCancellation, SearchJob};
use crate::infrastructure::everything_search::{
    self, Cursor, Filters, Interrupted, Page, PageRequest, Unavailable,
};
use crate::workers::tagged_results_worker::supplement_everything_text;

const PAGE_BUDGET: Duration = Duration::from_secs(3);
const REPLY_GRACE: Duration = Duration::from_millis(50);
const CANCEL_POLL: Duration = Duration::from_millis(15);

struct Request {
    text: String,
    mode: SearchMode,
    filters: Filters,
    cursor: Option<Cursor>,
    page: PageRequest,
    supplement: Option<(
        crate::app::global_search_state::service_filter::ServiceFilterSpec,
        HashSet<String>,
    )>,
    cancellation: SearchCancellation,
    abandoned: SearchCancellation,
    response: mpsc::Sender<Result<Page, Interrupted>>,
}

pub(in crate::workers::global_search_worker) struct Worker {
    pending: Arc<Mutex<Option<Request>>>,
    wake: SyncSender<()>,
}

impl Worker {
    fn start() -> Result<Self, Unavailable> {
        Self::start_with(|request| {
            let cancelled =
                || request.cancellation.is_cancelled() || request.abandoned.is_cancelled();
            let result = if let Some((filter, paths)) = request.supplement {
                let tags = request
                    .filters
                    .tags
                    .as_ref()
                    .expect("supplement requires tag assignments");
                supplement_everything_text(
                    &request.text,
                    tags,
                    filter,
                    paths,
                    request.page.limit,
                    cancelled,
                )
                .map(|items| Page {
                    items,
                    next: None,
                    total: None,
                })
                .ok_or(Interrupted::Cancelled)
            } else {
                everything_search::search(
                    SearchPattern {
                        text: &request.text,
                        mode: request.mode,
                    },
                    &request.filters,
                    request.cursor,
                    request.page,
                    cancelled,
                )
            };
            let _ = request.response.send(result);
        })
    }

    fn start_with(mut handle: impl FnMut(Request) + Send + 'static) -> Result<Self, Unavailable> {
        let pending = Arc::new(Mutex::new(None::<Request>));
        let slot = pending.clone();
        let (wake, receive) = mpsc::sync_channel(1);
        crate::spawn_named("global-search-everything", move || {
            while receive.recv().is_ok() {
                let request = slot.lock().unwrap().take();
                if let Some(request) = request.filter(|request| {
                    !request.cancellation.is_cancelled() && !request.abandoned.is_cancelled()
                }) {
                    handle(request);
                }
            }
        })
        .map_err(|_| Unavailable::Unresponsive)?;
        Ok(Self { pending, wake })
    }

    fn queue(&self, request: Request) -> Result<(), Unavailable> {
        // Only the latest request matters; a signal already pending wakes the
        // worker for the replacement just as it would for the old request.
        *self.pending.lock().unwrap() = Some(request);
        match self.wake.try_send(()) {
            Ok(()) | Err(TrySendError::Full(())) => Ok(()),
            Err(TrySendError::Disconnected(())) => Err(Unavailable::Unresponsive),
        }
    }

    pub(super) fn fetch(
        worker: &mut Option<Self>,
        job: &SearchJob,
        cursor: Option<Cursor>,
        limit: usize,
        supplement: Option<HashSet<String>>,
    ) -> Result<Page, Interrupted> {
        if worker.is_none() {
            *worker = Some(Self::start()?);
        }
        let active_worker = worker.as_ref().ok_or(Unavailable::Unresponsive)?;
        let (response, receiver) = mpsc::channel();
        let deadline = Instant::now() + PAGE_BUDGET;
        let abandoned = SearchCancellation::default();
        let queued = active_worker.queue(Request {
            text: job.query.clone(),
            mode: job.mode,
            filters: Filters {
                file: job.filter.to_protocol(),
                tags: job.everything_tags.clone(),
                created: job.filter.created,
            },
            cursor,
            page: PageRequest { limit, deadline },
            supplement: supplement.map(|paths| (job.filter, paths)),
            cancellation: job.cancellation.clone(),
            abandoned: abandoned.clone(),
            response,
        });
        if let Err(error) = queued {
            *worker = None;
            return Err(error.into());
        }
        let result = loop {
            if job.cancellation.is_cancelled() {
                break Err(Interrupted::Cancelled);
            }
            let Some(remaining) =
                (deadline + everything_search::batch_timeout(job.mode) + REPLY_GRACE)
                    .checked_duration_since(Instant::now())
            else {
                break Err(Unavailable::Unresponsive.into());
            };
            match receiver.recv_timeout(remaining.min(CANCEL_POLL)) {
                Ok(page) => break page,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) if job.cancellation.is_cancelled() => {
                    break Err(Interrupted::Cancelled);
                }
                Err(RecvTimeoutError::Disconnected) => {
                    break Err(Unavailable::Unresponsive.into());
                }
            }
        };
        // A stalled filesystem operation can never make us queue unbounded
        // work or keep the MTT worker waiting for it.
        abandoned.cancel();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workers::global_search_worker::{
        everything_page::dispatch, GlobalSearchResponse, SearchSource, MAX_SEARCH_RESULTS,
    };

    fn everything_job() -> SearchJob {
        SearchJob {
            query: "file".into(),
            mode: SearchMode::Text,
            source: SearchSource::Everything,
            offset: 0,
            page: None,
            limit: 25,
            filter: Default::default(),
            everything_tags: None,
            trace: None,
            cancellation: SearchCancellation::default(),
        }
    }

    #[test]
    fn newest_request_replaces_pending_work_while_the_worker_is_busy() {
        let (started, events) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let worker = Worker::start_with(move |request| {
            let first = request.text == "first";
            started.send(request.text).unwrap();
            if first {
                blocked.recv().unwrap();
            }
        })
        .unwrap();
        let request = |text: &str, cancellation| Request {
            text: text.into(),
            mode: SearchMode::Text,
            filters: Filters::default(),
            cursor: None,
            page: PageRequest {
                limit: 1,
                deadline: Instant::now() + PAGE_BUDGET,
            },
            supplement: None,
            cancellation,
            abandoned: SearchCancellation::default(),
            response: mpsc::channel().0,
        };
        worker
            .queue(request("first", SearchCancellation::default()))
            .unwrap();
        assert_eq!(events.recv_timeout(PAGE_BUDGET).unwrap(), "first");
        let obsolete = SearchCancellation::default();
        worker.queue(request("obsolete", obsolete.clone())).unwrap();
        obsolete.cancel();
        worker
            .queue(request("latest", SearchCancellation::default()))
            .unwrap();
        release.send(()).unwrap();
        assert_eq!(events.recv_timeout(PAGE_BUDGET).unwrap(), "latest");
    }

    fn worker_with_replies(
        replies: impl IntoIterator<Item = Result<Page, Interrupted>, IntoIter: Send + 'static>,
    ) -> Option<Worker> {
        let mut replies = replies.into_iter();
        Some(
            Worker::start_with(move |request| {
                request.response.send(replies.next().unwrap()).unwrap();
            })
            .unwrap(),
        )
    }

    #[test]
    fn everything_can_return_no_matches_without_falling_back() {
        let (send, receive) = mpsc::channel();
        let mut job = everything_job();
        assert!(dispatch(
            &mut worker_with_replies([Ok(Page {
                items: vec![],
                next: None,
                total: None,
            })]),
            &mut job,
            &send,
            &eframe::egui::Context::default(),
        ));
        assert!(matches!(
            receive.try_recv().unwrap(),
            GlobalSearchResponse::Results { source: SearchSource::Everything, items, next_page: None, total_matches: Some(0), .. }
            if items.is_empty()
        ));
    }

    #[test]
    fn everything_publishes_the_first_page_before_loading_the_rest() {
        let (send, receive) = mpsc::channel();
        let mut job = everything_job();
        let result = |index| mtt_search_protocol::SearchResultItem {
            name: format!("file-{index}.txt"),
            full_path: format!(r"C:\Data\file-{index}.txt"),
            is_dir: false,
            size: 0,
        };
        assert!(dispatch(
            &mut worker_with_replies([
                Ok(Page {
                    items: (0..3).map(result).collect(),
                    next: Some(Cursor::test_boundary()),
                    total: None,
                }),
                Ok(Page {
                    items: (2..750).map(result).collect(),
                    next: None,
                    total: None,
                }),
            ]),
            &mut job,
            &send,
            &eframe::egui::Context::default(),
        ));
        // The first rows reach the UI as soon as Everything answers.
        assert!(matches!(
            receive.try_recv().unwrap(),
            GlobalSearchResponse::Results {
                source: SearchSource::Everything,
                items,
                offset: 0,
                next_page: Some(_),
                prefetching: true,
                ..
            } if items.len() == 3
        ));
        // The rest follows after them, without the duplicate.
        assert!(matches!(
            receive.try_recv().unwrap(),
            GlobalSearchResponse::Results {
                source: SearchSource::Everything,
                items,
                offset: 3,
                limit,
                next_page: None,
                total_matches: Some(750),
                prefetching: false,
                ..
            } if items.len() == 747 && limit == MAX_SEARCH_RESULTS - 3
        ));
        assert!(receive.try_recv().is_err());
    }

    #[test]
    fn a_truncated_scan_reports_everythings_total_only_when_every_page_had_it() {
        let result = |index| mtt_search_protocol::SearchResultItem {
            name: format!("file-{index}.txt"),
            full_path: format!(r"C:\Data\file-{index}.txt"),
            is_dir: false,
            size: 0,
        };
        let total_for = |first_total| {
            let (send, receive) = mpsc::channel();
            let mut job = everything_job();
            assert!(dispatch(
                &mut worker_with_replies([
                    Ok(Page {
                        items: (0..3).map(result).collect(),
                        next: Some(Cursor::test_boundary()),
                        total: first_total,
                    }),
                    Ok(Page {
                        items: (3..MAX_SEARCH_RESULTS).map(result).collect(),
                        next: Some(Cursor::test_boundary()),
                        total: Some(84_399),
                    }),
                ]),
                &mut job,
                &send,
                &eframe::egui::Context::default(),
            ));
            let _first_page = receive.try_recv().unwrap();
            match receive.try_recv().unwrap() {
                GlobalSearchResponse::Results {
                    total_matches,
                    next_page: Some(_),
                    ..
                } => total_matches,
                _ => panic!("expected results"),
            }
        };
        assert_eq!(total_for(Some(84_399)), Some(84_399));
        assert_eq!(total_for(None), None);
    }

    #[test]
    fn everything_disconnection_restarts_the_search_with_mtt() {
        let (send, receive) = mpsc::channel();
        let mut job = everything_job();
        job.offset = 25;
        assert!(!dispatch(
            &mut worker_with_replies([
                Ok(Page {
                    items: vec![mtt_search_protocol::SearchResultItem {
                        name: "file.txt".into(),
                        full_path: r"C:\Data\file.txt".into(),
                        is_dir: false,
                        size: 0,
                    }],
                    next: Some(Cursor::test_boundary()),
                    total: None,
                }),
                Err(Unavailable::Missing.into()),
            ]),
            &mut job,
            &send,
            &eframe::egui::Context::default(),
        ));
        assert_eq!(job.offset, 0);
        assert!(job.page.is_none());
        assert_eq!(job.source, SearchSource::MttFallback(Unavailable::Missing));
        assert!(matches!(
            receive.try_recv().unwrap(),
            GlobalSearchResponse::Results {
                offset: 25,
                prefetching: true,
                ..
            }
        ));
        assert!(matches!(
            receive.try_recv().unwrap(),
            GlobalSearchResponse::EverythingFallback {
                reason: Unavailable::Missing,
                ..
            }
        ));
        assert!(receive.try_recv().is_err());
    }

    #[test]
    fn shifted_everything_page_is_replaced_from_the_beginning() {
        let (send, receive) = mpsc::channel();
        let mut job = everything_job();
        job.offset = 25;
        assert!(dispatch(
            &mut worker_with_replies([
                Err(Unavailable::IndexChanged.into()),
                Ok(Page {
                    items: vec![],
                    next: None,
                    total: None,
                }),
            ]),
            &mut job,
            &send,
            &eframe::egui::Context::default(),
        ));
        assert!(matches!(
            receive.try_recv().unwrap(),
            GlobalSearchResponse::Results {
                source: SearchSource::Everything,
                offset: 0,
                ..
            }
        ));
    }
}
