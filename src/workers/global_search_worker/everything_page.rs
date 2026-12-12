use std::collections::HashSet;
use std::sync::mpsc::Sender;

use mtt_search_protocol::search_pattern::{SearchMode, SearchPattern};

use super::{GlobalSearchResponse, PageCursor, SearchJob, SearchSource, MAX_SEARCH_RESULTS};
use crate::infrastructure::everything_search::{Interrupted, Unavailable};
use crate::workers::tagged_results_worker::normalize_search_path_key;

mod request_worker;
pub(super) use request_worker::Worker;

/// Returns false when the job should restart on the MTT engine.
pub(super) fn dispatch(
    worker: &mut Option<Worker>,
    job: &mut SearchJob,
    sender: &Sender<GlobalSearchResponse>,
    ctx: &eframe::egui::Context,
) -> bool {
    if job.source != SearchSource::Everything
        || job.limit == 0
        || job.offset >= MAX_SEARCH_RESULTS
        || (SearchPattern {
            text: &job.query,
            mode: job.mode,
        })
        .is_empty()
    {
        return false;
    }
    if let Some(trace) = job.trace {
        trace.stage("worker_started");
    }
    let mut cursor = match job.page.take() {
        Some(PageCursor::Everything(cursor)) => Some(cursor),
        _ => None,
    };
    let mut trace = job.trace.take();
    // Every path delivered for this search, and how many were published.
    let mut seen = HashSet::new();
    let mut published = 0usize;
    let mut restarted = false;
    // Everything's total stays usable only while every page reports it.
    let mut total_known = true;
    loop {
        let limit = MAX_SEARCH_RESULTS.saturating_sub(job.offset) as usize;
        if job.cancellation.is_cancelled() {
            return true;
        }
        // The first page is as small as the UI asked for, so rows appear as
        // fast as Everything answers; the rest follows in large pages.
        let page_limit = if published == 0 {
            (job.limit as usize).clamp(1, limit)
        } else {
            limit - published
        };
        match Worker::fetch(worker, job, cursor.take(), page_limit, None) {
            Ok(page) => {
                total_known &= page.total.is_some();
                let mut items: Vec<_> = page
                    .items
                    .into_iter()
                    .filter(|item| seen.insert(item.full_path.clone()))
                    .collect();
                let next = page.next;
                let done = next.is_none() || published + items.len() >= limit;
                if done
                    && job.mode == SearchMode::Text
                    && job.everything_tags.is_some()
                    && published + items.len() < limit
                {
                    let paths = seen
                        .iter()
                        .map(|path: &String| normalize_search_path_key(path))
                        .collect();
                    let room = limit - published - items.len();
                    match Worker::fetch(worker, job, None, room, Some(paths)) {
                        Ok(supplement) => items.extend(supplement.items),
                        Err(error) => return finish_with_error(job, error, sender, ctx),
                    }
                }
                if items.is_empty() && !done {
                    // A scan slice without matches still counts as progress.
                    let _ = sender.send(GlobalSearchResponse::EverythingProgress {
                        query: job.query.clone(),
                        cancellation: job.cancellation.clone(),
                    });
                    ctx.request_repaint();
                    cursor = next;
                    continue;
                }
                if job.cancellation.is_cancelled() {
                    return true;
                }
                let delivered = published + items.len();
                // A finished scan counts itself, whatever the filters.
                let total = if next.is_none() {
                    u32::try_from(delivered)
                        .ok()
                        .map(|len| job.offset.saturating_add(len))
                } else {
                    page.total.filter(|_| total_known)
                };
                if let Some(trace) = trace.take() {
                    trace.stage("page_ready");
                }
                let _ = sender.send(GlobalSearchResponse::Results {
                    query: job.query.clone(),
                    source: job.source,
                    items,
                    offset: job.offset.saturating_add(published as u32),
                    limit: page_limit as u32,
                    next_page: next.clone().map(PageCursor::Everything),
                    total_matches: total,
                    prefetching: !done,
                    trace: None,
                    cancellation: job.cancellation.clone(),
                });
                ctx.request_repaint();
                if done {
                    return true;
                }
                published = delivered;
                cursor = next;
            }
            Err(Interrupted::Unavailable(Unavailable::IndexChanged)) if !restarted => {
                // Start over; the next page replaces what was published.
                seen.clear();
                published = 0;
                total_known = true;
                job.offset = 0;
                restarted = true;
            }
            Err(error) => return finish_with_error(job, error, sender, ctx),
        }
    }
}

/// Reports a failed Everything search. Returns false when the job should
/// restart on the MTT engine.
fn finish_with_error(
    job: &mut SearchJob,
    error: Interrupted,
    sender: &Sender<GlobalSearchResponse>,
    ctx: &eframe::egui::Context,
) -> bool {
    match error {
        Interrupted::Pattern(message) => {
            let _ = sender.send(GlobalSearchResponse::Error {
                query: job.query.clone(),
                source: job.source,
                message: message.into(),
                cancellation: job.cancellation.clone(),
            });
            ctx.request_repaint();
        }
        Interrupted::Unavailable(reason) if !job.cancellation.is_cancelled() => {
            job.source = SearchSource::MttFallback(reason);
            job.page = None;
            job.offset = 0;
            let _ = sender.send(GlobalSearchResponse::EverythingFallback {
                query: job.query.clone(),
                reason,
                cancellation: job.cancellation.clone(),
            });
            ctx.request_repaint();
            return false;
        }
        _ => {}
    }
    true
}
