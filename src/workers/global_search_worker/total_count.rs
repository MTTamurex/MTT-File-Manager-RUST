use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use super::page_fetch::with_retry;
use super::{FirstPageTrace, GlobalSearchResponse, SearchCancellation};
use crate::infrastructure::global_search;
use mtt_search_protocol::search_pattern::{SearchMode, SearchPattern, REGEX_MATCH_FAILED};
use mtt_search_protocol::SearchFilter;

/// Lets a quick follow-up keystroke cancel the count before it starts.
const COUNT_DELAY: Duration = Duration::from_millis(150);

pub(super) struct CountRequest {
    query: String,
    mode: SearchMode,
    filter: SearchFilter,
    local_total_matches: u32,
    source: super::SearchSource,
    cancellation: SearchCancellation,
    due_at: Instant,
    trace: Option<FirstPageTrace>,
}

impl CountRequest {
    pub(super) fn new(
        query: String,
        mode: SearchMode,
        filter: SearchFilter,
        local_total_matches: u32,
        source: super::SearchSource,
        cancellation: SearchCancellation,
        trace: Option<FirstPageTrace>,
    ) -> Self {
        Self {
            query,
            mode,
            filter,
            local_total_matches,
            source,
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
            let result = load_exact_service_total_matches(
                SearchPattern {
                    text: &request.query,
                    mode: request.mode,
                },
                &request.filter,
                &request.cancellation,
            );
            if request.cancellation.is_cancelled() {
                if let Some(trace) = request.trace {
                    trace.stage("exact_count_cancelled");
                }
                continue;
            }
            if let Some(trace) = request.trace {
                trace.stage("exact_count_finished");
            }

            let response = match result {
                Ok(Some(service_total)) => GlobalSearchResponse::TotalCount {
                    query: request.query,
                    total_matches: service_total.saturating_add(request.local_total_matches),
                    cancellation: request.cancellation,
                },
                Err(message) if message == REGEX_MATCH_FAILED => GlobalSearchResponse::Error {
                    query: request.query,
                    source: request.source,
                    message,
                    cancellation: request.cancellation,
                },
                Ok(None) => continue,
                Err(error) => {
                    log::debug!("[GLOBAL-SEARCH] Exact total count unavailable: {}", error);
                    continue;
                }
            };
            if sender.send(response).is_err() {
                break;
            }
            ctx.request_repaint();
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

/// The service total, or `None` when cancelled or when the count stopped at
/// the service time budget (a partial count would show a wrong total).
fn load_exact_service_total_matches(
    pattern: SearchPattern<'_>,
    filter: &SearchFilter,
    cancellation: &SearchCancellation,
) -> Result<Option<u32>, String> {
    let count = with_retry(cancellation, |is_cancelled| {
        global_search::count_matches(pattern, filter, is_cancelled)
    })?;
    Ok(count.and_then(|(total, complete)| complete.then_some(total)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_latest_queued_count_is_selected() {
        let (sender, receiver) = mpsc::channel();
        let mut old = CountRequest::new(
            "first".into(),
            SearchMode::Text,
            SearchFilter::default(),
            0,
            super::super::SearchSource::Mtt,
            SearchCancellation::default(),
            None,
        );
        old.due_at = Instant::now();
        let mut latest = CountRequest::new(
            "second".into(),
            SearchMode::Text,
            SearchFilter::default(),
            0,
            super::super::SearchSource::Mtt,
            SearchCancellation::default(),
            None,
        );
        latest.due_at = Instant::now();
        sender.send(old).unwrap();
        sender.send(latest).unwrap();

        assert_eq!(receive_due_count(&receiver).unwrap().query, "second");
    }

    #[test]
    fn a_pending_count_does_not_run_before_its_deadline() {
        let (sender, receiver) = mpsc::channel();
        let mut request = CountRequest::new(
            "first".into(),
            SearchMode::Text,
            SearchFilter::default(),
            0,
            super::super::SearchSource::Mtt,
            SearchCancellation::default(),
            None,
        );
        request.due_at = Instant::now() + Duration::from_millis(20);
        sender.send(request).unwrap();

        let request = receive_due_count(&receiver).unwrap();
        assert!(Instant::now() >= request.due_at);
    }
}
