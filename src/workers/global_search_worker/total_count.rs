use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use super::{query_service_with_retry, FirstPageTrace, GlobalSearchResponse, SearchCancellation};

const COUNT_DELAY: Duration = Duration::from_millis(500);
const COUNT_PAGE_LIMIT: u32 = 1_000;

pub(super) struct CountRequest {
    query: String,
    local_total_matches: u32,
    cancellation: SearchCancellation,
    due_at: Instant,
    trace: Option<FirstPageTrace>,
}

impl CountRequest {
    pub(super) fn new(
        query: String,
        local_total_matches: u32,
        cancellation: SearchCancellation,
        trace: Option<FirstPageTrace>,
    ) -> Self {
        Self {
            query,
            local_total_matches,
            cancellation,
            due_at: Instant::now() + COUNT_DELAY,
            trace,
        }
    }
}

fn receive_due_count(receiver: &Receiver<CountRequest>) -> Option<CountRequest> {
    let mut pending = receiver.recv().ok()?;
    loop {
        if let Some(latest) = receiver.try_iter().last() {
            pending = latest;
        }
        match receiver.recv_timeout(pending.due_at.saturating_duration_since(Instant::now())) {
            Ok(replacement) => pending = replacement,
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) if pending.cancellation.is_cancelled() => {
                pending = receiver.recv().ok()?;
            }
            Err(RecvTimeoutError::Timeout) => return Some(pending),
        }
    }
}

pub(super) fn start_worker(
    sender: Sender<GlobalSearchResponse>,
    ctx: eframe::egui::Context,
) -> Option<Sender<CountRequest>> {
    let (requests, receiver) = mpsc::channel();
    let spawned = crate::spawn_named("global-search-total-count", move || {
        while let Some(request) = receive_due_count(&receiver) {
            if let Some(trace) = request.trace {
                trace.stage("exact_count_started");
            }
            let result = load_exact_service_total_matches(&request.query, &request.cancellation);
            if request.cancellation.is_cancelled() {
                if let Some(trace) = request.trace {
                    trace.stage("exact_count_cancelled");
                }
                continue;
            }
            if let Some(trace) = request.trace {
                trace.stage("exact_count_finished");
            }

            match result {
                Ok(Some(service_total)) => {
                    let response = GlobalSearchResponse::TotalCount {
                        query: request.query,
                        total_matches: service_total.saturating_add(request.local_total_matches),
                        cancellation: request.cancellation,
                    };
                    if sender.send(response).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
                Ok(None) => {}
                Err(error) => {
                    log::debug!("[GLOBAL-SEARCH] Exact total count unavailable: {}", error);
                }
            }
        }
    });
    match spawned {
        Ok(_) => Some(requests),
        Err(error) => {
            log::error!(
                "[GLOBAL-SEARCH] Failed to spawn total count worker: {}",
                error
            );
            None
        }
    }
}

fn load_exact_service_total_matches(
    query: &str,
    cancellation: &SearchCancellation,
) -> Result<Option<u32>, String> {
    let mut offset = 0u32;
    loop {
        let Some(page) = query_service_with_retry(query, offset, COUNT_PAGE_LIMIT, cancellation)?
        else {
            return Ok(None);
        };
        let page_len = page.items.len() as u32;

        if !page.has_more {
            return Ok(Some(
                page.total_matches
                    .unwrap_or(offset.saturating_add(page_len)),
            ));
        }
        if page_len == 0 {
            return Ok(Some(offset));
        }
        offset = offset.saturating_add(page_len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_latest_queued_count_is_selected() {
        let (sender, receiver) = mpsc::channel();
        let mut old = CountRequest::new("first".into(), 0, SearchCancellation::default(), None);
        old.due_at = Instant::now();
        let mut latest = CountRequest::new("second".into(), 0, SearchCancellation::default(), None);
        latest.due_at = Instant::now();
        sender.send(old).unwrap();
        sender.send(latest).unwrap();

        assert_eq!(receive_due_count(&receiver).unwrap().query, "second");
    }

    #[test]
    fn a_pending_count_does_not_run_before_its_deadline() {
        let (sender, receiver) = mpsc::channel();
        let mut request = CountRequest::new("first".into(), 0, SearchCancellation::default(), None);
        request.due_at = Instant::now() + Duration::from_millis(20);
        sender.send(request).unwrap();

        let request = receive_due_count(&receiver).unwrap();
        assert!(Instant::now() >= request.due_at);
    }
}
