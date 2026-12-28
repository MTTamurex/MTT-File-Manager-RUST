//! Optional Everything index, queried in the interactive user's session.
mod candidates;
pub(crate) mod protocol;
mod regex_prefilter;
mod transport;
pub(crate) mod window;

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mtt_search_protocol::name_query::NameQuery;
use mtt_search_protocol::search_pattern::{SearchMode, SearchPattern, INVALID_REGEX};
use mtt_search_protocol::{SearchResultItem, MAX_QUERY_TEXT_LEN};
use rustc_hash::FxHashMap;

use crate::app::global_search_state::service_filter::SearchFilter;
use crate::app::global_search_state::{DriveFilter, GlobalSearchTagFilter};
use crate::workers::tagged_results_worker::tag_filter_matches_ids;

use self::candidates::{filter_terms, filter_terms_exact, index_query, result_item};
use self::transport::{find_instance, Instance, ReplyWindow};

/// Group the alternatives so they cannot escape the other search terms.
fn drive_term(drives: DriveFilter) -> Option<String> {
    let letters = drives.letters();
    match letters.as_slice() {
        [] => None,
        [drive] => Some(format!("{drive}:")),
        _ => {
            let terms: Vec<_> = letters.iter().map(|drive| format!("{drive}:")).collect();
            Some(format!("<{}>", terms.join("|")))
        }
    }
}

// A batch started just before a scan slice ends still has time to reply.
const TEXT_BATCH_TIMEOUT: Duration = Duration::from_secs(1);
// Everything runs a regex against every indexed name, which takes over a
// second on large indexes even when the literal prefilter applies.
const REGEX_BATCH_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) fn batch_timeout(mode: SearchMode) -> Duration {
    match mode {
        SearchMode::Text => TEXT_BATCH_TIMEOUT,
        SearchMode::Regex => REGEX_BATCH_TIMEOUT,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    Missing,
    Loading,
    Unresponsive,
    IndexChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Interrupted {
    Unavailable(Unavailable),
    Cancelled,
    Pattern(&'static str),
}

impl From<Unavailable> for Interrupted {
    fn from(reason: Unavailable) -> Self {
        Self::Unavailable(reason)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    instance: Instance,
    // Index and exact path of the last consumed candidate (visible or not).
    raw_offset: u32,
    anchor: OsString,
}

#[cfg(test)]
impl Cursor {
    pub(crate) fn test_boundary() -> Self {
        Self {
            instance: Instance::default(),
            raw_offset: 0,
            anchor: OsString::from(r"C:\Data\file.txt"),
        }
    }
}

pub(crate) struct Page {
    pub items: Vec<SearchResultItem>,
    pub next: Option<Cursor>,
    /// Count of all results, when Everything's total is known to be exact.
    pub total: Option<u32>,
}

pub(crate) struct PageRequest {
    pub(crate) limit: usize,
    pub(crate) deadline: Instant,
}

#[derive(Clone)]
pub struct TagFilter {
    pub(crate) selection: GlobalSearchTagFilter,
    pub(crate) assignments: Arc<FxHashMap<String, Vec<i64>>>,
    pub(crate) epoch: u64,
    pub(crate) paths: Arc<FxHashMap<PathBuf, Vec<i64>>>,
}

#[derive(Default)]
pub(crate) struct Filters {
    pub(crate) file: SearchFilter,
    pub(crate) tags: Option<TagFilter>,
    pub(crate) created: (Option<u64>, Option<u64>),
}

pub(crate) fn search(
    pattern: SearchPattern<'_>,
    filters: &Filters,
    cursor: Option<Cursor>,
    page: PageRequest,
    cancelled: impl Fn() -> bool,
) -> Result<Page, Interrupted> {
    let instance = if let Some(cursor) = &cursor {
        cursor.instance.ensure_loaded(page.deadline)?;
        cursor.instance
    } else {
        find_instance(page.deadline)?
    };
    search_instance(instance, pattern, filters, cursor, page, cancelled)
}

fn search_instance(
    instance: Instance,
    pattern: SearchPattern<'_>,
    filters: &Filters,
    cursor: Option<Cursor>,
    page: PageRequest,
    cancelled: impl Fn() -> bool,
) -> Result<Page, Interrupted> {
    let matcher = match pattern.mode {
        SearchMode::Text => {
            if pattern.text.len() > MAX_QUERY_TEXT_LEN {
                return Err(Interrupted::Pattern("Search query too long"));
            }
            Some(NameQuery::new(pattern.text))
        }
        SearchMode::Regex => {
            if pattern.text.len() > MAX_QUERY_TEXT_LEN || pattern.text.contains('\0') {
                return Err(Interrupted::Pattern(INVALID_REGEX));
            }
            None
        }
    };
    let mut items = Vec::with_capacity(page.limit.min(1024));
    if pattern.is_empty()
        || matcher.as_ref().is_some_and(NameQuery::is_empty)
        || filters.tags.as_ref().is_some_and(|tags| {
            !tags
                .assignments
                .values()
                .any(|ids| tag_filter_matches_ids(&tags.selection, ids))
        })
    {
        return Ok(Page {
            items,
            next: None,
            total: Some(0),
        });
    }
    let candidate_query = match &matcher {
        Some(matcher) => Some(index_query(matcher, filters)),
        None => regex_prefilter::index_query(pattern.text, filter_terms(filters)),
    };
    let query = match &candidate_query {
        Some(text) => SearchPattern::from(text.as_str()),
        None => pattern,
    };
    // Everything's total counts what the local checks keep only when it
    // evaluates the whole pattern and every filter itself.
    let mut exact = matcher.is_none()
        && filter_terms_exact(filters)
        && (candidate_query.is_some() || filter_terms(filters).is_empty());
    let mut total = None;
    let reply = ReplyWindow::new(page.limit).ok_or(Unavailable::Unresponsive)?;
    let mut cursor = cursor;
    let mut progressed = false;
    let mut seen = HashSet::new();
    loop {
        if cancelled() {
            return Err(Interrupted::Cancelled);
        }
        if progressed && Instant::now() >= page.deadline {
            return Ok(Page {
                items,
                next: cursor,
                total: total.filter(|_| exact),
            });
        }
        let mut raw_offset = cursor.as_ref().map_or(0, |cursor| cursor.raw_offset);
        let batch = reply.batch(
            instance,
            query,
            raw_offset,
            protocol::Fields {
                created: filters.created != (None, None),
                modified: false,
            },
            Instant::now() + batch_timeout(pattern.mode),
            &cancelled,
        )?;
        total = Some(batch.total);
        let mut entries = batch.entries.into_iter();
        if let Some(previous) = &cursor {
            if entries.next().map(|entry| entry.path).as_ref() != Some(&previous.anchor) {
                return Err(Unavailable::IndexChanged.into());
            }
            raw_offset += 1;
        }
        while let Some(entry) = entries.next() {
            if cancelled() {
                return Err(Interrupted::Cancelled);
            }
            if progressed && Instant::now() >= page.deadline {
                return Ok(Page {
                    items,
                    next: cursor,
                    total: total.filter(|_| exact),
                });
            }
            match result_item(&entry, matcher.as_ref(), filters) {
                Some(item) if seen.insert(item.full_path.clone()) => items.push(item),
                // A dropped entry means the total overcounts.
                _ => exact = false,
            }
            cursor = Some(Cursor {
                instance,
                raw_offset,
                anchor: entry.path,
            });
            progressed = true;
            raw_offset += 1;
            if items.len() == page.limit {
                return Ok(Page {
                    items,
                    next: (batch.has_more || entries.len() > 0)
                        .then_some(cursor)
                        .flatten(),
                    total: total.filter(|_| exact),
                });
            }
        }
        if !batch.has_more {
            return Ok(Page {
                items,
                next: None,
                total: total.filter(|_| exact),
            });
        }
    }
}

#[cfg(test)]
mod tests;
