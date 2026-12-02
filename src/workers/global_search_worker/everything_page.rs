use std::collections::HashSet;
use std::sync::mpsc::Sender;

use mtt_search_protocol::search_pattern::{SearchMode, SearchPattern};

use super::{GlobalSearchResponse, PageCursor, SearchJob, SearchSource, MAX_SEARCH_RESULTS};
use crate::infrastructure::everything_search::{Interrupted, Page, Unavailable};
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
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut restarted = false;
    // Everything's total stays usable only while every page reports it.
    let mut total_known = true;
    // Scan slices keep the watchdog informed without publishing partial results.
    let (result, limit) = loop {
        let limit = MAX_SEARCH_RESULTS.saturating_sub(job.offset) as usize;
        if job.cancellation.is_cancelled() {
            break (Err(Interrupted::Cancelled), limit);
        }
        match Worker::fetch(worker, job, cursor.take(), limit - items.len(), None) {
            Ok(page) => {
                total_known &= page.total.is_some();
                items.extend(
                    page.items
                        .into_iter()
                        .filter(|item| seen.insert(item.full_path.clone())),
                );
                let next = page.next;
                if next.is_none() || items.len() == limit {
                    if job.mode == SearchMode::Text
                        && job.everything_tags.is_some()
                        && items.len() < limit
                    {
                        let paths = items
                            .iter()
                            .map(|item| normalize_search_path_key(&item.full_path))
                            .collect();
                        match Worker::fetch(worker, job, None, limit - items.len(), Some(paths)) {
                            Ok(supplement) => items.extend(supplement.items),
                            Err(error) => break (Err(error), limit),
                        }
                    }
                    // A finished scan counts itself, whatever the filters.
                    let total = if next.is_none() {
                        u32::try_from(items.len())
                            .ok()
                            .map(|len| job.offset.saturating_add(len))
                    } else {
                        page.total.filter(|_| total_known)
                    };
                    break (Ok(Page { items, next, total }), limit);
                }
                cursor = next;
                let _ = sender.send(GlobalSearchResponse::EverythingProgress {
                    query: job.query.clone(),
                    cancellation: job.cancellation.clone(),
                });
                ctx.request_repaint();
            }
            Err(Interrupted::Unavailable(Unavailable::IndexChanged)) if !restarted => {
                items.clear();
                seen.clear();
                total_known = true;
                job.offset = 0;
                restarted = true;
            }
            Err(error) => break (Err(error), limit),
        }
    };
    match result {
        Ok(page) if !job.cancellation.is_cancelled() => {
            if let Some(trace) = job.trace {
                trace.stage("page_ready");
            }
            let _ = sender.send(GlobalSearchResponse::Results {
                query: job.query.clone(),
                source: job.source,
                items: page.items,
                offset: job.offset,
                limit: limit as u32,
                next_page: page.next.map(PageCursor::Everything),
                total_matches: page.total,
                prefetching: false,
                trace: job.trace,
                cancellation: job.cancellation.clone(),
            });
            ctx.request_repaint();
        }
        Err(Interrupted::Pattern(message)) => {
            let _ = sender.send(GlobalSearchResponse::Error {
                query: job.query.clone(),
                source: job.source,
                message: message.into(),
                cancellation: job.cancellation.clone(),
            });
            ctx.request_repaint();
        }
        Err(Interrupted::Unavailable(reason)) if !job.cancellation.is_cancelled() => {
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
