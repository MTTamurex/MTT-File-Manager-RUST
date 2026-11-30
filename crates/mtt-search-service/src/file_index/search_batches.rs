use std::collections::HashMap;
use std::time::{Duration, Instant};

use memchr::memmem::Finder;
use mtt_search_protocol::name_query::NameQuery;

use super::{matches_all_tokens, IndexState, SearchResult, VolumeIndex};
use crate::path_resolver;
use crate::volume_indices::VolumeIndexHandle;

const CONNECTION_CHECK_INTERVAL: usize = 4_096;
const MAX_BATCH_SIZE: usize = 8_192;
const INDEX_TIME_BUDGET: Duration = Duration::from_millis(1_500);

struct Matcher<'a> {
    masks: Option<NameQuery>,
    tokens: Vec<&'a str>,
    finders: Vec<Finder<'a>>,
    ascii_tokens: bool,
    lowercase: Vec<u8>,
}

impl Matcher<'_> {
    fn matches(&mut self, name: &str) -> bool {
        if !name.is_ascii() {
            return match &self.masks {
                Some(masks) => masks.matches(name),
                None => matches_all_tokens(name, &self.tokens),
            };
        }

        self.lowercase.clear();
        self.lowercase.extend_from_slice(name.as_bytes());
        self.lowercase.make_ascii_lowercase();
        if let Some(masks) = &self.masks {
            return masks.matches_lowercase(std::str::from_utf8(&self.lowercase).expect("ASCII"));
        }
        self.ascii_tokens
            && self
                .finders
                .iter()
                .all(|finder| finder.find(&self.lowercase).is_some())
    }
}

enum BatchEnd {
    VolumeComplete,
    BatchFull,
    BudgetExhausted,
}

/// Visit matching candidates in volume and FRN order. Returns true only if all
/// volumes were exhausted. The visitor runs after the volume read lock drops.
pub(crate) fn visit_search_batches(
    handles: &[VolumeIndexHandle],
    query: &str,
    first_batch_size: usize,
    candidate_limit: usize,
    mut check_connection: impl FnMut() -> Result<(), String>,
    mut visit: impl FnMut(Vec<SearchResult>) -> Result<bool, String>,
) -> Result<bool, String> {
    let lowercase_query = query.to_lowercase();
    let tokens: Vec<_> = lowercase_query.split_whitespace().collect();
    if tokens.is_empty() || candidate_limit == 0 {
        return Ok(true);
    }

    let mut matcher = Matcher {
        masks: NameQuery::uses_masks_or_alternatives(query).then(|| NameQuery::new(query)),
        finders: tokens
            .iter()
            .map(|term| Finder::new(term.as_bytes()))
            .collect(),
        ascii_tokens: tokens.iter().all(|term| term.is_ascii()),
        tokens,
        lowercase: Vec::with_capacity(512),
    };
    let _active_operation = crate::memory_trim::begin_active_operation("search");
    let mut batch_size = first_batch_size.clamp(1, MAX_BATCH_SIZE);
    let mut candidates_left = candidate_limit;
    let mut index_time_left = INDEX_TIME_BUDGET;

    for handle in handles {
        let mut after = None;
        loop {
            check_connection()?;
            let started = Instant::now();
            let deadline = started + index_time_left;
            let (batch, end) = {
                let Some(index) = handle.try_read_for(index_time_left) else {
                    return Ok(false);
                };
                read_batch(
                    &index,
                    &mut matcher,
                    &mut after,
                    batch_size.min(candidates_left),
                    deadline,
                    &mut check_connection,
                )?
            };
            index_time_left = index_time_left.saturating_sub(started.elapsed());
            candidates_left -= batch.len();
            if !batch.is_empty() && !visit(batch)? {
                return Ok(false);
            }

            match end {
                BatchEnd::VolumeComplete => break,
                BatchEnd::BatchFull => batch_size = (batch_size * 2).min(MAX_BATCH_SIZE),
                BatchEnd::BudgetExhausted => return Ok(false),
            }
        }
    }
    Ok(true)
}

fn read_batch(
    index: &VolumeIndex,
    matcher: &mut Matcher<'_>,
    after: &mut Option<u64>,
    limit: usize,
    deadline: Instant,
    check_connection: &mut impl FnMut() -> Result<(), String>,
) -> Result<(Vec<SearchResult>, BatchEnd), String> {
    if !matches!(index.state, IndexState::Ready) {
        return Ok((Vec::new(), BatchEnd::VolumeComplete));
    }
    if Instant::now() >= deadline {
        return Ok((Vec::new(), BatchEnd::BudgetExhausted));
    }

    let mut batch = Vec::with_capacity(limit);
    let mut dir_path_cache = HashMap::new();
    for (position, (&frn, record)) in index.records.iter_sorted_after(*after).enumerate() {
        if (position + 1).is_multiple_of(CONNECTION_CHECK_INTERVAL) {
            check_connection()?;
            if Instant::now() >= deadline {
                return Ok((batch, BatchEnd::BudgetExhausted));
            }
        }

        let name = index.names.get(record.name_ref());
        if !matcher.matches(name) {
            continue;
        }
        let Some(full_path) = path_resolver::resolve_path_cached(frn, index, &mut dir_path_cache)
        else {
            continue;
        };
        // At the candidate cap, resolve one lookahead only to distinguish an
        // exhausted index from a truncated one. Never pass it to the visitor.
        if limit == 0 {
            return Ok((batch, BatchEnd::BudgetExhausted));
        }

        batch.push(SearchResult {
            name: name.to_owned(),
            full_path,
            is_dir: record.is_dir(),
            size: record.size,
        });
        if batch.len() == limit {
            *after = Some(frn);
            return Ok((batch, BatchEnd::BatchFull));
        }
    }
    Ok((batch, BatchEnd::VolumeComplete))
}
