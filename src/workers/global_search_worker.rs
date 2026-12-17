//! Worker thread for global file search via the MTT Search Service.
//! Follows the same Request/Response pattern as file_operation_worker.rs.

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender};

use mtt_search_protocol::search_pattern::{
    SearchMode, SearchPattern, INVALID_REGEX, REGEX_MATCH_FAILED, REGEX_UNSUPPORTED,
};
use mtt_search_protocol::{IndexStatusInfo, SearchResultItem, VolumeStatus};

mod continuation;
mod engine;
mod everything_page;
mod first_page_trace;
mod page_fetch;
mod routing;
mod search_cancellation;
mod status_delivery;
mod total_count;
pub use engine::SearchSource;
pub(crate) use engine::{SearchEngine, ENGINE_PREFERENCE};
pub use first_page_trace::FirstPageTrace;
pub use page_fetch::PageCursor;
pub use routing::start_global_search_worker;
pub use search_cancellation::SearchCancellation;

use crate::app::global_search_state::service_filter::ServiceFilterSpec;
use crate::infrastructure::everything_search::TagFilter;

pub(crate) const MAX_SEARCH_RESULTS: u32 = 10_000;

/// One page request, from the UI or a prefetch.
struct SearchJob {
    query: String,
    mode: SearchMode,
    source: SearchSource,
    offset: u32,
    page: Option<PageCursor>,
    limit: u32,
    filter: ServiceFilterSpec,
    everything_tags: Option<TagFilter>,
    trace: Option<FirstPageTrace>,
    cancellation: SearchCancellation,
}

/// Requests sent from the UI to the global search worker.
pub enum GlobalSearchRequest {
    /// Search for files matching the query.
    Search {
        query: String,
        mode: SearchMode,
        source: SearchSource,
        /// Results the UI already holds for this search.
        offset: u32,
        /// `None` for the first page, else the previous page's `next_page`.
        page: Option<PageCursor>,
        limit: u32,
        filter: ServiceFilterSpec,
        everything_tags: Option<TagFilter>,
        trace: Option<FirstPageTrace>,
        cancellation: SearchCancellation,
    },
    /// Check if the search service is available.
    CheckStatus,
    /// Enable or disable proactive status polling while the overlay is open.
    SetStatusTracking { active: bool },
    /// Folder search in the session index: answers `None` when no session
    /// volume covers the folder.
    FolderSearch(FolderSearchRequest),
}

pub struct FolderSearchRequest {
    pub query: String,
    pub root: String,
    pub limit: usize,
    pub cancelled: Box<dyn Fn() -> bool + Send>,
    pub reply: Sender<Option<(Vec<SearchResultItem>, bool)>>,
}

/// Responses sent from the global search worker to the UI.
pub enum GlobalSearchResponse {
    /// Search results for a given query.
    Results {
        query: String,
        source: SearchSource,
        items: Vec<SearchResultItem>,
        offset: u32,
        limit: u32,
        next_page: Option<PageCursor>,
        total_matches: Option<u32>,
        /// The worker fetches the continuation of this page by itself.
        prefetching: bool,
        trace: Option<FirstPageTrace>,
        cancellation: SearchCancellation,
    },
    TotalCount {
        query: String,
        total_matches: u32,
        cancellation: SearchCancellation,
    },
    EverythingProgress {
        query: String,
        cancellation: SearchCancellation,
    },
    EverythingFallback {
        query: String,
        reason: crate::infrastructure::everything_search::Unavailable,
        cancellation: SearchCancellation,
    },
    /// Service availability status.
    Status {
        /// The service answers, or this app's own index has items.
        available: bool,
        /// The service itself answers.
        service_available: bool,
        total_indexed: u64,
        session_total_indexed: u64,
        indexing_in_progress: bool,
        volumes: Vec<VolumeStatus>,
        /// Drives indexed by this app because the service cannot see them.
        session_volumes: Vec<crate::infrastructure::user_session_search::SessionVolumeStatus>,
    },
    /// Error message.
    Error {
        query: String,
        source: SearchSource,
        message: String,
        cancellation: SearchCancellation,
    },
}

const OFFLINE_FAILURE_THRESHOLD: u8 = 3;
const STATUS_RETRY_COUNT: usize = 1;
const MIN_QUERY_LEN_FOR_EXACT_TOTAL_COUNT: usize = 2;
const ACTIVE_STATUS_POLL_MS: u64 = 250;
const IDLE_STATUS_POLL_MS: u64 = 1_000;
/// Matches the UI's own availability check while the service is offline.
const OFFLINE_STATUS_POLL_MS: u64 = 5_000;

fn is_transient_ipc_error(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    m.contains("all pipe instances are busy")
        || m.contains("no process is on the other end of the pipe")
        || m.contains("pipe closed during read")
        || m.contains("search service timeout")
        || m.contains("peeknamedpipe failed")
        || m.contains("readfile failed")
        || m.contains("writefile failed")
        || message == mtt_search_protocol::SEARCH_INDEX_BUSY
}

fn normalize_result_path(path: &str) -> String {
    let lower = path.to_ascii_lowercase();
    let stripped = lower.strip_prefix(r"\\?\").unwrap_or(&lower);

    if stripped.len() > 3 {
        stripped.trim_end_matches('\\').to_string()
    } else {
        stripped.to_string()
    }
}

fn service_volume_letters(volumes: &[VolumeStatus]) -> HashSet<char> {
    volumes.iter().map(|volume| volume.drive_letter).collect()
}

fn volume_is_actively_scanning(volume: &VolumeStatus) -> bool {
    volume.state == "scanning"
}

/// Folder sizes are not served yet: poll fast so the progress toast moves.
fn volume_is_preparing_folder_sizes(volume: &VolumeStatus) -> bool {
    volume.sizes_loading || volume.access_scope_progress.is_some()
}

fn status_poll_interval(
    tracking_active: bool,
    service_available: bool,
    consecutive_failures: u8,
    volumes: &[VolumeStatus],
) -> Option<std::time::Duration> {
    if !tracking_active {
        return None;
    }

    Some(
        // Declared offline after repeated failures: polling fast would only
        // repeat the failure. User actions still request a check at once.
        if !service_available && consecutive_failures >= OFFLINE_FAILURE_THRESHOLD {
            std::time::Duration::from_millis(OFFLINE_STATUS_POLL_MS)
        } else if !service_available
            || (volumes.is_empty() && !crate::infrastructure::indexing_drives::indexes_nothing())
            || volumes.iter().any(|volume| {
                volume_is_actively_scanning(volume) || volume_is_preparing_folder_sizes(volume)
            })
        {
            std::time::Duration::from_millis(ACTIVE_STATUS_POLL_MS)
        } else {
            std::time::Duration::from_millis(IDLE_STATUS_POLL_MS)
        },
    )
}

fn append_unique_items(
    target: &mut Vec<SearchResultItem>,
    extra: Vec<SearchResultItem>,
    max_limit: usize,
) {
    if target.len() >= max_limit {
        return;
    }

    let mut seen_paths = HashSet::with_capacity((target.len() + extra.len()).min(2048));
    for item in target.iter() {
        seen_paths.insert(normalize_result_path(&item.full_path));
    }

    for item in extra {
        if target.len() >= max_limit {
            break;
        }

        let key = normalize_result_path(&item.full_path);
        if seen_paths.insert(key) {
            target.push(item);
        }
    }
}

fn should_load_exact_total_matches(pattern: SearchPattern<'_>) -> bool {
    match pattern.mode {
        SearchMode::Text => pattern.text.chars().count() >= MIN_QUERY_LEN_FOR_EXACT_TOTAL_COUNT,
        SearchMode::Regex => !pattern.is_empty(),
    }
}

/// Reads the drives with indexing off. Warns once per failure streak: the
/// status poll repeats every second, and an older service never answers.
fn refresh_indexing_drives() {
    static FAILING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    match crate::infrastructure::indexing_drives::refresh_from_service() {
        Ok(()) => FAILING.store(false, std::sync::atomic::Ordering::Relaxed),
        Err(error) if FAILING.swap(true, std::sync::atomic::Ordering::Relaxed) => {
            log::debug!("[GLOBAL-SEARCH] Indexing drive list refresh failed: {error}");
        }
        Err(error) => {
            log::warn!("[GLOBAL-SEARCH] Indexing drive list refresh failed: {error}");
        }
    }
}

/// What the worker last learned from the search service.
#[derive(Default)]
struct ServiceState {
    available: bool,
    total_indexed: u64,
    volumes: Vec<VolumeStatus>,
    executable_path: String,
    consecutive_failures: u8,
    last_sent: Option<status_delivery::StatusSnapshot>,
}

fn refresh_and_send_status(
    sender: &Sender<GlobalSearchResponse>,
    session_index: &mut crate::infrastructure::user_session_search::UserSessionSearchIndex,
    service: &mut ServiceState,
) -> bool {
    let ping_ok = crate::infrastructure::global_search::ping();
    let mut status_ok: Option<IndexStatusInfo> = None;
    let mut last_error: Option<String> = None;

    if ping_ok {
        for attempt in 0..STATUS_RETRY_COUNT {
            match crate::infrastructure::global_search::get_status() {
                Ok(status) => {
                    status_ok = Some(status);
                    break;
                }
                Err(e) => {
                    last_error = Some(e.clone());
                    if attempt + 1 < STATUS_RETRY_COUNT && is_transient_ipc_error(&e) {
                        std::thread::sleep(std::time::Duration::from_millis(140));
                        continue;
                    }
                    break;
                }
            }
        }

        if let Some(status) = status_ok {
            if service.executable_path != status.service_executable_path {
                log::info!(
                    "[GLOBAL-SEARCH] Connected to service binary: {}",
                    status.service_executable_path
                );
                service.executable_path = status.service_executable_path.clone();
            }
            service.available = true;
            service.total_indexed = status.total_files_indexed;
            service.volumes = status.volumes.clone();
            if service.consecutive_failures > 0 {
                log::info!(
                    "[GLOBAL-SEARCH] Service status available again after {} failed checks",
                    service.consecutive_failures
                );
            }
            service.consecutive_failures = 0;
            refresh_indexing_drives();
        } else {
            service.consecutive_failures = service.consecutive_failures.saturating_add(1);
            let transient = last_error.as_deref().is_some_and(is_transient_ipc_error);
            if !(transient && service.available)
                && service.consecutive_failures >= OFFLINE_FAILURE_THRESHOLD
            {
                service.available = false;
            }
            if let Some(error) = last_error.as_deref() {
                if service.consecutive_failures == 1 {
                    log::warn!(
                        "[GLOBAL-SEARCH] Service status refresh failed attempts={} reason={}",
                        STATUS_RETRY_COUNT,
                        error
                    );
                } else {
                    log::debug!(
                        "[GLOBAL-SEARCH] Service status refresh failed consecutive_failures={} reason={}",
                        service.consecutive_failures,
                        error
                    );
                }
            }
        }
    } else {
        service.consecutive_failures = service.consecutive_failures.saturating_add(1);
        if service.consecutive_failures >= OFFLINE_FAILURE_THRESHOLD {
            service.available = false;
        }
        if service.consecutive_failures == 1 {
            log::warn!("[GLOBAL-SEARCH] Search service ping failed");
        } else {
            log::debug!(
                "[GLOBAL-SEARCH] Search service ping failed consecutive_failures={}",
                service.consecutive_failures
            );
        }
    }

    let service_volume_letters = service_volume_letters(&service.volumes);
    session_index.refresh(&service_volume_letters, service.available, false);
    let local_total = session_index.total_indexed();
    let available = service.available || session_index.has_indexed_items();
    let total_indexed = service.total_indexed;
    let indexing_in_progress = service.volumes.iter().any(volume_is_actively_scanning);
    // While the service reports progress, every status is delivered: the
    // indexing and folder-size notices also act on elapsed time.
    let reporting_progress = service.available
        && service.volumes.iter().any(|volume| {
            volume_is_actively_scanning(volume) || volume_is_preparing_folder_sizes(volume)
        });

    status_delivery::deliver(
        sender,
        &mut service.last_sent,
        reporting_progress,
        status_delivery::StatusSnapshot {
            available,
            service_available: service.available,
            total_indexed,
            session_total_indexed: local_total,
            indexing_in_progress,
            volumes: service.volumes.clone(),
            session_volumes: session_index.volume_statuses(),
        },
    )
}

fn start_mtt_search_worker(
    receiver: Receiver<GlobalSearchRequest>,
    sender: Sender<GlobalSearchResponse>,
    ctx: eframe::egui::Context,
) {
    std::thread::spawn(move || {
        let total_count_sender = total_count::start_worker(sender.clone(), ctx.clone());
        let mut service = ServiceState::default();
        let mut status_tracking_active = false;
        let mut session_index =
            crate::infrastructure::user_session_search::UserSessionSearchIndex::new();

        // Prime status push at worker startup.
        refresh_and_send_status(&sender, &mut session_index, &mut service);
        ctx.request_repaint();

        // Next page of the current search, fetched unless the UI sends a
        // newer search first.
        let mut pending_prefetch = None;
        loop {
            let initial_request = if pending_prefetch.is_some() {
                receiver.try_recv().ok()
            } else {
                match status_poll_interval(
                    status_tracking_active,
                    service.available,
                    service.consecutive_failures,
                    &service.volumes,
                ) {
                    Some(timeout) => match receiver.recv_timeout(timeout) {
                        Ok(request) => Some(request),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    },
                    None => match receiver.recv_timeout(std::time::Duration::from_secs(30)) {
                        Ok(request) => Some(request),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            // PERF-06: even while idle (search overlay closed),
                            // drain completed background rescan deliveries so a
                            // finished scan does not linger in the channel holding
                            // a full volume's worth of items alongside the stale
                            // in-memory index.
                            session_index.drain_completed_rescans();
                            continue;
                        }
                        Err(_) => break,
                    },
                }
            };

            // ── Coalesce: drain the channel, keeping only the latest Search
            //    and noting whether any CheckStatus was enqueued. ──────────
            // A newer search from the UI replaces the prefetch below.
            let prefetching = pending_prefetch.is_some();
            let mut latest_search = pending_prefetch.take();
            let mut pending_status_check = initial_request.is_none() && !prefetching;
            let mut next_tracking_state: Option<bool> = None;
            // Whether the UI received something it needs a pass for.
            let mut delivered = false;

            for request in initial_request.into_iter().chain(receiver.try_iter()) {
                match request {
                    search @ GlobalSearchRequest::Search { .. } => {
                        // A cancelled Everything fallback may arrive from the
                        // other queue after a newer MTT search.
                        if let Some(job) = search
                            .into_search_job()
                            .filter(|job| !job.cancellation.is_cancelled())
                        {
                            latest_search = Some(job);
                        }
                    }
                    GlobalSearchRequest::CheckStatus => {
                        pending_status_check = true;
                    }
                    GlobalSearchRequest::SetStatusTracking { active } => {
                        next_tracking_state = Some(active);
                    }
                    GlobalSearchRequest::FolderSearch(request) => {
                        session_index.drain_completed_rescans();
                        let result = session_index.search_in_folder(
                            &request.query,
                            &request.root,
                            request.limit,
                            &request.cancelled,
                        );
                        let _ = request.reply.send(result);
                        delivered = true;
                    }
                }
            }

            if let Some(active) = next_tracking_state {
                status_tracking_active = active;
                if active {
                    pending_status_check = true;
                    // A view that starts tracking may have reset its copy of
                    // the status (e.g. the overlay clears its session count).
                    service.last_sent = None;
                }
            }

            // ── Search always takes priority over status checks ──────────
            if let Some(job) = latest_search.filter(|job| !job.cancellation.is_cancelled()) {
                delivered = true;
                let SearchJob {
                    query,
                    mode,
                    source,
                    offset,
                    page,
                    limit,
                    filter,
                    everything_tags: _,
                    trace,
                    cancellation,
                } = job;
                if let Some(trace) = trace {
                    trace.stage("worker_started");
                }
                // Session matches follow the service ones; without a session
                // cursor the UI count is the best session position known.
                let session_offset = match page {
                    Some(PageCursor::Session(consumed)) => consumed,
                    _ => offset as usize,
                };
                let pattern = SearchPattern { text: &query, mode };
                if pattern.is_empty() || limit == 0 {
                    let _ = sender.send(GlobalSearchResponse::Results {
                        query,
                        source,
                        items: Vec::new(),
                        offset,
                        limit,
                        next_page: None,
                        total_matches: Some(0),
                        prefetching: false,
                        trace,
                        cancellation,
                    });
                    // Don't cascade into a status check — let the periodic timer handle it.
                    ctx.request_repaint();
                    continue;
                }

                let send_error = |query, message, cancellation| {
                    let _ = sender.send(GlobalSearchResponse::Error {
                        query,
                        source,
                        message,
                        cancellation,
                    });
                    ctx.request_repaint();
                };
                let mut matcher = match pattern.compile() {
                    Ok(matcher) => matcher,
                    Err(error) => {
                        send_error(query, error.to_owned(), cancellation);
                        continue;
                    }
                };

                // Never scan drives in the query path; use cached session index only.
                session_index.poll_fast_updates();
                if cancellation.is_cancelled() {
                    if let Some(trace) = trace {
                        trace.stage("cancelled_after_session_updates");
                    }
                    continue;
                }

                if let Some(trace) = trace {
                    trace.stage("service_query_started");
                }
                let service_filter = filter.to_protocol();
                let fetched = page_fetch::fetch_page(
                    &session_index,
                    pattern,
                    &mut matcher,
                    &service_filter,
                    page,
                    limit,
                    &cancellation,
                );
                if let Some(trace) = trace {
                    trace.stage("service_query_finished");
                }
                match fetched {
                    Ok(None) => {
                        if let Some(trace) = trace {
                            trace.stage("query_cancelled");
                        }
                    }
                    Ok(Some(fetched)) => {
                        // Every page before this one was delivered, so the
                        // last page knows the exact total.
                        let total_matches = fetched
                            .next_page
                            .is_none()
                            .then(|| offset.saturating_add(fetched.items.len() as u32));
                        if let Some(trace) = trace {
                            trace.stage("page_ready");
                        }
                        let delivered = fetched.items.len() as u32;
                        pending_prefetch = continuation::next_job(continuation::Delivered {
                            query: &query,
                            mode,
                            source,
                            filter,
                            cancellation: &cancellation,
                            offset,
                            delivered,
                            next_page: fetched.next_page.as_ref(),
                        });
                        let _ = sender.send(GlobalSearchResponse::Results {
                            query: query.clone(),
                            source,
                            items: fetched.items,
                            offset,
                            limit,
                            next_page: fetched.next_page,
                            total_matches,
                            prefetching: pending_prefetch.is_some(),
                            trace,
                            cancellation: cancellation.clone(),
                        });
                        ctx.request_repaint();

                        if let Some(count_sender) = total_count_sender.as_ref().filter(|_| {
                            offset == 0
                                && total_matches.is_none()
                                && should_load_exact_total_matches(pattern)
                                && !cancellation.is_cancelled()
                        }) {
                            let local_total_matches = match session_index.count_matching(
                                &mut matcher,
                                &service_filter,
                                || cancellation.is_cancelled(),
                            ) {
                                Ok(Some(total)) => total,
                                Ok(None) => continue,
                                Err(error) => {
                                    pending_prefetch = None;
                                    send_error(query, error.to_owned(), cancellation);
                                    continue;
                                }
                            };
                            let _ = count_sender.send(total_count::CountRequest::new(
                                query,
                                mode,
                                service_filter,
                                local_total_matches,
                                source,
                                cancellation,
                                trace,
                            ));
                        }
                    }
                    Err(e) => {
                        if matches!(
                            e.as_str(),
                            INVALID_REGEX | REGEX_MATCH_FAILED | REGEX_UNSUPPORTED
                        ) {
                            send_error(query, e, cancellation);
                            continue;
                        }
                        let transient = is_transient_ipc_error(&e);
                        if transient {
                            let _ = crate::infrastructure::global_search::warm_index();
                            refresh_and_send_status(&sender, &mut session_index, &mut service);
                        }
                        if cancellation.is_cancelled() {
                            continue;
                        }

                        let local = match page_fetch::with_session_matches(
                            Vec::new(),
                            session_offset,
                            limit as usize,
                            |offset, limit| {
                                session_index.search_matching(
                                    &mut matcher,
                                    &service_filter,
                                    offset,
                                    limit,
                                    || cancellation.is_cancelled(),
                                )
                            },
                        ) {
                            Ok(Some(local)) => local,
                            Ok(None) => continue,
                            Err(error) => {
                                send_error(query, error.to_owned(), cancellation);
                                continue;
                            }
                        };
                        let can_use_local_only = !service.available
                            && service.total_indexed == 0
                            && !local.items.is_empty();

                        if can_use_local_only {
                            let local_total_matches = match session_index.count_matching(
                                &mut matcher,
                                &service_filter,
                                || cancellation.is_cancelled(),
                            ) {
                                Ok(Some(total)) => total,
                                Ok(None) => continue,
                                Err(error) => {
                                    send_error(query, error.to_owned(), cancellation);
                                    continue;
                                }
                            };
                            log::warn!(
                                "[GLOBAL-SEARCH] Service unavailable, using session-only fallback: {}",
                                e
                            );
                            if let Some(trace) = trace {
                                trace.stage("session_fallback_page_ready");
                            }
                            pending_prefetch = continuation::next_job(continuation::Delivered {
                                query: &query,
                                mode,
                                source,
                                filter,
                                cancellation: &cancellation,
                                offset,
                                delivered: local.items.len() as u32,
                                next_page: local.next_page.as_ref(),
                            });
                            let _ = sender.send(GlobalSearchResponse::Results {
                                total_matches: Some(local_total_matches),
                                query,
                                source,
                                items: local.items,
                                offset,
                                limit,
                                next_page: local.next_page,
                                prefetching: pending_prefetch.is_some(),
                                trace,
                                cancellation,
                            });
                        } else {
                            if let Some(trace) = trace {
                                trace.stage("query_failed");
                            }
                            send_error(query, e, cancellation);
                        }
                    }
                }
                // Don't cascade status check after search — keeps the worker responsive.
            } else if pending_status_check {
                // Only process status check when no search is pending.
                delivered = refresh_and_send_status(&sender, &mut session_index, &mut service);
            }

            if delivered {
                ctx.request_repaint();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_service_is_polled_at_the_ui_cadence() {
        assert_eq!(
            status_poll_interval(false, false, OFFLINE_FAILURE_THRESHOLD, &[]),
            None,
            "no polling without tracking"
        );
        assert_eq!(
            status_poll_interval(true, false, OFFLINE_FAILURE_THRESHOLD, &[]),
            Some(std::time::Duration::from_millis(OFFLINE_STATUS_POLL_MS))
        );
    }

    #[test]
    fn unconfirmed_service_is_still_polled_fast() {
        // Before the failure threshold the service may just be starting.
        assert_eq!(
            status_poll_interval(true, false, OFFLINE_FAILURE_THRESHOLD - 1, &[]),
            Some(std::time::Duration::from_millis(ACTIVE_STATUS_POLL_MS))
        );
    }

    #[test]
    fn single_character_queries_use_global_service_without_exact_total_count() {
        assert!(!SearchPattern::from("E").is_empty());
        assert!(!should_load_exact_total_matches("E".into()));
    }

    #[test]
    fn multi_character_queries_can_load_exact_total_count() {
        assert!(should_load_exact_total_matches("em".into()));
        assert!(should_load_exact_total_matches(SearchPattern {
            text: ".",
            mode: SearchMode::Regex,
        }));
    }
}
