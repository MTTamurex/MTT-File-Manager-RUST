//! Text-name matching spread over several threads. The records are split
//! into FRN-ordered runs; one wave scans a run per thread at once, and the
//! matches are handed back run by run, still in FRN order.
//!
//! Regex matching stays on one thread: its compiled matcher is not shared
//! across threads.

use std::sync::OnceLock;

use rayon::prelude::*;

use super::query_matcher::TextMatcher;
use super::record_filter::RecordFilter;
use super::{FileRecord, VolumeIndex};

/// Records per run: small enough that the first wave returns quickly when
/// the first page fills from the first runs.
const RUN_RECORDS: usize = 16_384;
const MAX_THREADS: usize = 8;

/// A pool of its own, so a search never queues behind other parallel work.
fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(MAX_THREADS);
        if threads < 2 {
            return None;
        }
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|index| format!("search-scan-{index}"))
            .build()
            .ok()
    })
    .as_ref()
}

/// How a parallel scan ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ParallelEnd {
    /// Every record after the start was scanned.
    Completed,
    /// `on_run` asked to stop.
    Stopped,
    /// `between_waves` asked to stop; every record up to the last run handed
    /// to `on_run` was scanned.
    Interrupted,
}

/// A text matcher per scan thread.
pub(crate) struct ParallelText {
    pool: &'static rayon::ThreadPool,
    matchers: Vec<TextMatcher>,
}

impl ParallelText {
    /// `None` when the query has no terms or the machine has a single core.
    pub(crate) fn new(query: &str) -> Option<Self> {
        let pool = pool()?;
        let matchers = (0..pool.current_num_threads())
            .map(|_| TextMatcher::new(query))
            .collect::<Option<Vec<_>>>()?;
        Some(Self { pool, matchers })
    }

    /// Scan the records after `after`. For each run, in FRN order, `on_run`
    /// receives the matching records and the last FRN the run examined;
    /// `between_waves` runs after each wave.
    pub(crate) fn scan<'i>(
        &mut self,
        index: &'i VolumeIndex,
        filter: &RecordFilter,
        after: Option<u64>,
        mut between_waves: impl FnMut() -> Result<bool, String>,
        mut on_run: impl FnMut(Vec<(u64, &'i FileRecord)>, Option<u64>) -> Result<bool, String>,
    ) -> Result<ParallelEnd, String> {
        let mut runs = index
            .records
            .sorted_runs_after(after, RUN_RECORDS)
            .into_iter();
        loop {
            let wave: Vec<_> = runs.by_ref().take(self.matchers.len()).collect();
            if wave.is_empty() {
                return Ok(ParallelEnd::Completed);
            }
            let matchers = &mut self.matchers;
            let scanned: Vec<_> = self.pool.install(|| {
                matchers
                    .par_iter_mut()
                    .zip(wave)
                    .map(|(matcher, run)| {
                        let mut found = Vec::new();
                        let mut last = None;
                        for (&frn, record) in run {
                            last = Some(frn);
                            let name = index.names.get(record.name_ref());
                            if matcher.matches(name)
                                && filter.accepts(
                                    name,
                                    record.is_dir(),
                                    record.size,
                                    index.sizes_loaded,
                                )
                            {
                                found.push((frn, record));
                            }
                        }
                        (found, last)
                    })
                    .collect()
            });
            for (found, last) in scanned {
                if !on_run(found, last)? {
                    return Ok(ParallelEnd::Stopped);
                }
            }
            if runs.len() == 0 {
                return Ok(ParallelEnd::Completed);
            }
            if !between_waves()? {
                return Ok(ParallelEnd::Interrupted);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_index::{FileMetrics, IndexState};

    #[test]
    fn matches_come_back_in_frn_order_across_runs_and_waves() {
        let mut index = VolumeIndex::empty('C');
        index.state = IndexState::Ready;
        let total = RUN_RECORDS as u64 * 20 + 7;
        for frn in 10..10 + total {
            let name = if frn % 1_000 == 0 {
                "hit.txt"
            } else {
                "other.bin"
            };
            assert!(index.insert_sorted_record_untracked(
                frn,
                name,
                // Many parents: one folder with every record is slow to build.
                1_000_000 + frn / 64,
                false,
                false,
                FileMetrics::default()
            ));
        }
        let Some(mut scan) = ParallelText::new("hit") else {
            return; // single-core machine: the sequential path is used
        };
        let mut seen = Vec::new();
        let mut last_seen = None;

        let end = scan
            .scan(
                &index,
                &RecordFilter::default(),
                Some(2_000),
                || Ok(true),
                |found, last| {
                    seen.extend(found.into_iter().map(|(frn, _)| frn));
                    last_seen = last.or(last_seen);
                    Ok(true)
                },
            )
            .unwrap();

        let expected: Vec<u64> = (2_001..10 + total).filter(|frn| frn % 1_000 == 0).collect();
        assert_eq!(end, ParallelEnd::Completed);
        assert_eq!(seen, expected);
        assert_eq!(last_seen, Some(9 + total));
    }
}
