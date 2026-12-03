//! Folder search: name matches in a folder and all of its subfolders.
//!
//! Uses the same indexes as Global Search: the search service, then the
//! app's session index (virtual drives such as Cryptomator), and enumerates
//! the folder itself only when neither covers it: network shares and an older
//! or stopped service. Results stream through the folder-load channel as
//! `(generation, entries)` batches and end with the usual empty end-of-load
//! batch.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

use mtt_search_protocol::name_query::NameQuery;
use mtt_search_protocol::SEARCH_INDEX_BUSY;
use rayon::prelude::*;

use crate::domain::file_entry::FileEntry;
use crate::infrastructure::global_search::subtree_search;
use crate::infrastructure::windows::file_entry_probe::probe_file_entry;
use crate::infrastructure::windows::subtree_walk::{walk_subtree, WalkEnd};
use crate::workers::global_search_worker::{FolderSearchRequest, GlobalSearchRequest};

/// Most results one folder search shows.
pub const SUBTREE_SEARCH_LIMIT: usize = 10_000;
const SERVICE_PAGE_SIZE: usize = 1_000;
const BUSY_RETRIES: usize = 3;
const BUSY_RETRY_DELAY: Duration = Duration::from_millis(200);
const SESSION_REPLY_POLL: Duration = Duration::from_millis(100);
/// Probed and sent together, so large index answers paint progressively.
const PROBE_BATCH: usize = 1_000;

pub struct SubtreeSearchJob {
    pub generation: usize,
    pub base: PathBuf,
    pub query: String,
    pub show_hidden: bool,
    /// The panel's folder-load generation; the search stops once it moves on.
    pub generation_tracker: Arc<AtomicUsize>,
    pub sender: Sender<(usize, Vec<FileEntry>)>,
    /// Set when the search stopped at [`SUBTREE_SEARCH_LIMIT`].
    pub truncated: Arc<AtomicBool>,
    /// Global Search's worker, which owns the session index.
    pub global_search: Sender<GlobalSearchRequest>,
    pub ui_ctx: eframe::egui::Context,
}

enum IndexEnd {
    Done {
        truncated: bool,
    },
    /// The index does not cover this folder; nothing was sent yet.
    Unavailable,
    Cancelled,
}

pub fn spawn(job: SubtreeSearchJob) {
    let spawned = std::thread::Builder::new()
        .name("subtree-search".into())
        .spawn(move || run(job));
    if let Err(error) = spawned {
        log::error!("[SUBTREE_SEARCH] Failed to start the search thread: {error}");
    }
}

fn run(job: SubtreeSearchJob) {
    let cancelled = || job.generation_tracker.load(Ordering::Relaxed) != job.generation;
    let send = |entries: Vec<FileEntry>| {
        if !entries.is_empty() && !cancelled() {
            let _ = job.sender.send((job.generation, entries));
            job.ui_ctx.request_repaint();
        }
    };

    let mut index_end = IndexEnd::Unavailable;
    if !is_remote(&job.base) {
        index_end = search_with_service(&job, &cancelled, &send);
        if matches!(index_end, IndexEnd::Unavailable) {
            index_end = search_with_session_index(&job, &cancelled, &send);
        }
    }
    let truncated = match index_end {
        IndexEnd::Done { truncated } => truncated,
        IndexEnd::Cancelled => false,
        IndexEnd::Unavailable => {
            let query = NameQuery::new(&job.query);
            let end = walk_subtree(
                &job.base,
                &query,
                job.show_hidden,
                SUBTREE_SEARCH_LIMIT,
                cancelled,
                send,
            );
            end == WalkEnd::Truncated
        }
    };
    job.truncated.store(truncated, Ordering::Relaxed);
    // End-of-load, also after cancellation: stale generations are discarded.
    let _ = job.sender.send((job.generation, Vec::new()));
    job.ui_ctx.request_repaint();
}

fn search_with_service(
    job: &SubtreeSearchJob,
    cancelled: &impl Fn() -> bool,
    send: &impl Fn(Vec<FileEntry>),
) -> IndexEnd {
    let root = job.base.to_string_lossy();
    let mut cursor = None;
    let mut found = 0usize;
    loop {
        let limit = SERVICE_PAGE_SIZE.min(SUBTREE_SEARCH_LIMIT - found) as u32;
        let page = match page_with_retry(&job.query, &root, cursor, limit, cancelled) {
            Ok(Some(page)) => page,
            Ok(None) => return IndexEnd::Cancelled,
            Err(error) if found == 0 => {
                log::info!("[SUBTREE_SEARCH] Service unavailable, enumerating instead: {error}");
                return IndexEnd::Unavailable;
            }
            Err(error) => {
                log::warn!("[SUBTREE_SEARCH] Service search stopped early: {error}");
                return IndexEnd::Done { truncated: false };
            }
        };
        found += page.items.len();
        send(probe(page.items, job.show_hidden));
        if cancelled() {
            return IndexEnd::Cancelled;
        }
        match page.next_cursor {
            None => return IndexEnd::Done { truncated: false },
            Some(_) if found >= SUBTREE_SEARCH_LIMIT => return IndexEnd::Done { truncated: true },
            next => cursor = next,
        }
    }
}

fn page_with_retry(
    query: &str,
    root: &str,
    cursor: Option<mtt_search_protocol::SearchCursor>,
    limit: u32,
    cancelled: &impl Fn() -> bool,
) -> Result<Option<crate::infrastructure::global_search::SearchPage>, String> {
    let mut attempt = 0;
    loop {
        match subtree_search(query, root, cursor, limit, cancelled) {
            Err(error) if error == SEARCH_INDEX_BUSY && attempt < BUSY_RETRIES => {
                attempt += 1;
                std::thread::sleep(BUSY_RETRY_DELAY);
                if cancelled() {
                    return Ok(None);
                }
            }
            result => return result,
        }
    }
}

/// Answers from the session index kept by Global Search's worker.
fn search_with_session_index(
    job: &SubtreeSearchJob,
    cancelled: &impl Fn() -> bool,
    send: &impl Fn(Vec<FileEntry>),
) -> IndexEnd {
    let (reply, answer) = mpsc::channel();
    let tracker = job.generation_tracker.clone();
    let generation = job.generation;
    let request = FolderSearchRequest {
        query: job.query.clone(),
        root: job.base.to_string_lossy().into_owned(),
        limit: SUBTREE_SEARCH_LIMIT,
        cancelled: Box::new(move || tracker.load(Ordering::Relaxed) != generation),
        reply,
    };
    if job
        .global_search
        .send(GlobalSearchRequest::FolderSearch(request))
        .is_err()
    {
        return IndexEnd::Unavailable;
    }
    let (items, truncated) = loop {
        match answer.recv_timeout(SESSION_REPLY_POLL) {
            Ok(Some(found)) => break found,
            Ok(None) | Err(RecvTimeoutError::Disconnected) => return IndexEnd::Unavailable,
            Err(RecvTimeoutError::Timeout) if cancelled() => return IndexEnd::Cancelled,
            Err(RecvTimeoutError::Timeout) => {}
        }
    };
    let mut items = items.into_iter().peekable();
    while items.peek().is_some() {
        if cancelled() {
            return IndexEnd::Cancelled;
        }
        send(probe(
            items.by_ref().take(PROBE_BATCH).collect(),
            job.show_hidden,
        ));
    }
    IndexEnd::Done { truncated }
}

/// Entries for index results that still exist (and are visible).
fn probe(items: Vec<mtt_search_protocol::SearchResultItem>, show_hidden: bool) -> Vec<FileEntry> {
    items
        .into_par_iter()
        .filter_map(|item| probe_file_entry(PathBuf::from(item.full_path), show_hidden))
        .collect()
}

/// Network shares: no local index covers them.
fn is_remote(path: &std::path::Path) -> bool {
    let text = path.to_string_lossy();
    text.starts_with(r"\\")
        || text.get(..2).is_some_and(|drive| {
            crate::infrastructure::windows::detect_drive_type(drive)
                == crate::infrastructure::windows::DriveType::Remote
        })
}
