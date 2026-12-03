use std::cmp::Ordering;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use mtt_search_protocol::{SearchCursor, SEARCH_INDEX_BUSY};

use super::parallel_scan::{ParallelEnd, ParallelText};
use super::query_matcher::QueryMatcher;
use super::record_filter::RecordFilter;
use super::{FileRecord, IndexState, SearchResult, VolumeIndex};
use crate::path_resolver;
use crate::volume_indices::VolumeIndexHandle;
use mtt_search_protocol::search_pattern::SearchMode;

const CONNECTION_CHECK_INTERVAL: usize = 4_096;
const MAX_BATCH_SIZE: usize = 8_192;
const INDEX_TIME_BUDGET: Duration = Duration::from_millis(1_500);

/// Candidates handed to the visitor: in the first batch (later batches
/// grow), and in the whole scan before it pauses.
#[derive(Clone, Copy)]
pub(crate) struct BatchLimits {
    pub first: usize,
    pub candidates: usize,
}

/// How a scan ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ScanEnd {
    /// Every volume from the start on was scanned and visited.
    Exhausted,
    /// The visitor asked to stop; it tracks where it stopped.
    VisitorStopped,
    /// The time budget, the candidate cap or a busy lock paused the scan.
    /// Everything up to the cursor was scanned and visited.
    Paused(SearchCursor),
}

enum BatchEnd {
    VolumeComplete,
    BatchFull,
    BudgetExhausted,
}

/// The single-threaded matcher, and the parallel one when the query allows.
struct Matchers {
    sequential: QueryMatcher,
    parallel: Option<ParallelText>,
}

struct Batch {
    results: Vec<SearchResult>,
    end: BatchEnd,
    /// Last record examined, matching or not.
    scanned_through: Option<u64>,
}

/// Visit matching candidates in drive-letter and FRN order, resuming after
/// `start`. `handles` must be sorted by drive letter. The visitor runs after
/// the volume read lock drops. Fails with [`SEARCH_INDEX_BUSY`] when a busy
/// lock prevents any progress.
pub(crate) fn visit_search_batches<'a>(
    handles: &[VolumeIndexHandle],
    query: impl Into<mtt_search_protocol::search_pattern::SearchPattern<'a>>,
    filter: &RecordFilter,
    start: Option<SearchCursor>,
    limits: BatchLimits,
    mut check_connection: impl FnMut() -> Result<(), String>,
    mut visit: impl FnMut(char, Vec<SearchResult>) -> Result<bool, String>,
) -> Result<ScanEnd, String> {
    let pattern = query.into();
    let Some(sequential) = QueryMatcher::new(pattern)? else {
        return Ok(ScanEnd::Exhausted);
    };
    let mut matchers = Matchers {
        sequential,
        parallel: (pattern.mode == SearchMode::Text)
            .then(|| ParallelText::new(pattern.text))
            .flatten(),
    };
    if limits.candidates == 0 {
        return Ok(ScanEnd::Exhausted);
    }

    let _active_operation = crate::memory_trim::begin_active_operation("search");
    let mut batch_size = limits.first.clamp(1, MAX_BATCH_SIZE);
    let mut candidates_left = limits.candidates;
    let mut index_time_left = INDEX_TIME_BUDGET;
    let mut position = start;

    for handle in handles {
        let mut after = None;
        let mut entered = false;
        loop {
            check_connection()?;
            let started = Instant::now();
            let (drive, batch) = {
                let Some(index) = handle.try_read_for(index_time_left) else {
                    return paused(position);
                };
                if !entered {
                    entered = true;
                    let drive = index.drive_letter.to_ascii_uppercase();
                    match start.map(|start| drive.cmp(&start.drive.to_ascii_uppercase())) {
                        Some(Ordering::Less) => break,
                        Some(Ordering::Equal) => after = start.map(|start| start.after_frn),
                        _ => {}
                    }
                }
                let batch = read_batch(
                    &index,
                    &mut matchers,
                    filter,
                    after,
                    batch_size.min(candidates_left),
                    started + index_time_left,
                    &mut check_connection,
                )?;
                (index.drive_letter, batch)
            };
            index_time_left = index_time_left.saturating_sub(started.elapsed());
            candidates_left -= batch.results.len();

            let complete = matches!(batch.end, BatchEnd::VolumeComplete);
            let scanned = if complete {
                Some(u64::MAX)
            } else {
                batch.scanned_through
            };
            if let Some(frn) = scanned {
                after = Some(frn);
                position = Some(SearchCursor {
                    drive,
                    after_frn: frn,
                });
            }
            if !batch.results.is_empty() && !visit(drive, batch.results)? {
                return Ok(ScanEnd::VisitorStopped);
            }

            match batch.end {
                BatchEnd::VolumeComplete => {}
                BatchEnd::BatchFull => batch_size = (batch_size * 2).min(MAX_BATCH_SIZE),
                BatchEnd::BudgetExhausted => return paused(position),
            }
            if candidates_left == 0 {
                return paused(position);
            }
            if complete {
                break;
            }
        }
    }
    Ok(ScanEnd::Exhausted)
}

fn paused(position: Option<SearchCursor>) -> Result<ScanEnd, String> {
    position
        .map(ScanEnd::Paused)
        .ok_or_else(|| SEARCH_INDEX_BUSY.to_owned())
}

fn read_batch(
    index: &VolumeIndex,
    matchers: &mut Matchers,
    filter: &RecordFilter,
    after: Option<u64>,
    limit: usize,
    deadline: Instant,
    check_connection: &mut impl FnMut() -> Result<(), String>,
) -> Result<Batch, String> {
    let batch = |results, end, scanned_through| Batch {
        results,
        end,
        scanned_through,
    };
    if !matches!(index.state, IndexState::Ready) || filter.skips_volume(index.drive_letter) {
        return Ok(batch(Vec::new(), BatchEnd::VolumeComplete, None));
    }
    if Instant::now() >= deadline {
        return Ok(batch(Vec::new(), BatchEnd::BudgetExhausted, None));
    }

    let mut results = Vec::with_capacity(limit.min(1_024));
    let mut caches = Caches::default();
    let mut scanned_through = None;

    if let Some(parallel) = matchers.parallel.as_mut() {
        let mut full = false;
        let end = parallel.scan(
            index,
            filter,
            after,
            || {
                check_connection()?;
                Ok(Instant::now() < deadline)
            },
            |found, last| {
                for (frn, record) in found {
                    scanned_through = Some(frn);
                    let name = index.names.get(record.name_ref());
                    if let Some(result) =
                        candidate(index, filter, frn, record, name, None, &mut caches)
                    {
                        results.push(result);
                        if results.len() == limit {
                            full = true;
                            return Ok(false);
                        }
                    }
                }
                scanned_through = last.or(scanned_through);
                Ok(true)
            },
        )?;
        let end = match end {
            ParallelEnd::Completed => BatchEnd::VolumeComplete,
            ParallelEnd::Stopped if full => BatchEnd::BatchFull,
            ParallelEnd::Stopped | ParallelEnd::Interrupted => BatchEnd::BudgetExhausted,
        };
        return Ok(batch(results, end, scanned_through));
    }

    let matcher = &mut matchers.sequential;
    let check_interval = matcher.progress_check_interval(CONNECTION_CHECK_INTERVAL);
    let regex = matches!(*matcher, QueryMatcher::Regex(_));
    for (position, (&frn, record)) in index.records.iter_sorted_after(after).enumerate() {
        let check_connection_now = (position + 1).is_multiple_of(check_interval);
        if check_connection_now {
            check_connection()?;
        }
        if (regex || check_connection_now) && Instant::now() >= deadline {
            return Ok(batch(results, BatchEnd::BudgetExhausted, scanned_through));
        }
        scanned_through = Some(frn);

        let name = index.names.get(record.name_ref());
        let match_error = match matcher.matches(name, || {
            filter.accepts(name, record.is_dir(), record.size, index.sizes_loaded)
        }) {
            Ok(false) => continue,
            result => result.err(),
        };
        let Some(result) = candidate(index, filter, frn, record, name, match_error, &mut caches)
        else {
            continue;
        };
        results.push(result);
        if results.len() == limit {
            return Ok(batch(results, BatchEnd::BatchFull, scanned_through));
        }
    }
    Ok(batch(results, BatchEnd::VolumeComplete, scanned_through))
}

#[derive(Default)]
struct Caches {
    dir_paths: HashMap<u64, String>,
    subtree: HashMap<u64, bool>,
}

/// The result for a record whose name and filter matched, unless it lies
/// outside the subtree scope or its path cannot be resolved.
fn candidate(
    index: &VolumeIndex,
    filter: &RecordFilter,
    frn: u64,
    record: &FileRecord,
    name: &str,
    match_error: Option<&'static str>,
    caches: &mut Caches,
) -> Option<SearchResult> {
    if filter
        .subtree()
        .is_some_and(|scope| !scope.contains_parent(index, record.parent_ref, &mut caches.subtree))
    {
        return None;
    }
    let full_path = path_resolver::resolve_path_cached(frn, index, &mut caches.dir_paths)?;
    Some(SearchResult {
        frn,
        parent_security: super::parent_security(index, frn, record.parent_ref),
        match_error,
        name: name.to_owned(),
        full_path,
        is_dir: record.is_dir(),
        size: record.size,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::volume_indices::handle_from;

    fn volume(drive: char, names: &[&str]) -> VolumeIndexHandle {
        let mut index = VolumeIndex::empty(drive);
        index.state = IndexState::Ready;
        for (position, name) in names.iter().enumerate() {
            assert!(index.insert_record(position as u64 + 10, name, 5, false, false));
        }
        handle_from(index)
    }

    fn collect(
        handles: &[VolumeIndexHandle],
        start: Option<SearchCursor>,
        candidate_limit: usize,
    ) -> (Vec<String>, ScanEnd) {
        let mut names = Vec::new();
        let end = visit_search_batches(
            handles,
            ".txt",
            &RecordFilter::default(),
            start,
            BatchLimits {
                first: 1,
                candidates: candidate_limit,
            },
            || Ok(()),
            |_, batch| {
                names.extend(batch.into_iter().map(|result| result.name));
                Ok(true)
            },
        )
        .unwrap();
        (names, end)
    }

    #[test]
    fn a_paused_scan_resumes_exactly_after_its_cursor_across_volumes() {
        let handles = [
            volume('C', &["a.txt", "skip.bin", "b.txt"]),
            volume('D', &["c.txt", "d.txt"]),
        ];

        let (first, end) = collect(&handles, None, 3);
        assert_eq!(first, ["a.txt", "b.txt", "c.txt"]);
        let ScanEnd::Paused(cursor) = end else {
            panic!("the candidate cap pauses the scan");
        };
        assert_eq!(cursor.drive, 'D');

        let (rest, end) = collect(&handles, Some(cursor), 100);
        assert_eq!(rest, ["d.txt"]);
        assert_eq!(end, ScanEnd::Exhausted);
    }

    #[test]
    fn a_cursor_past_a_volume_skips_it_entirely() {
        let handles = [volume('C', &["a.txt"]), volume('D', &["b.txt"])];
        let cursor = SearchCursor {
            drive: 'C',
            after_frn: u64::MAX,
        };

        let (names, end) = collect(&handles, Some(cursor), 100);

        assert_eq!(names, ["b.txt"]);
        assert_eq!(end, ScanEnd::Exhausted);
    }

    #[test]
    fn a_busy_lock_without_progress_is_reported_as_busy() {
        let handle = volume('C', &["a.txt"]);
        let _writer = handle.write();

        let result = visit_search_batches(
            std::slice::from_ref(&handle),
            ".txt",
            &RecordFilter::default(),
            None,
            BatchLimits {
                first: 1,
                candidates: 100,
            },
            || Ok(()),
            |_, _| Ok(true),
        );

        assert_eq!(result, Err(SEARCH_INDEX_BUSY.to_owned()));
    }

    #[test]
    fn the_filter_applies_before_paging_and_skips_other_drives() {
        let handles = [
            volume('C', &["a.txt", "clip.mp4", "b.txt", "movie.MKV"]),
            volume('D', &["other.mp4"]),
        ];
        let videos_on_c = RecordFilter::new(&mtt_search_protocol::SearchFilter {
            extensions: vec!["mp4".into(), "mkv".into()],
            drive: Some('C'),
            ..Default::default()
        });
        let mut names = Vec::new();

        let end = visit_search_batches(
            &handles,
            ".",
            &videos_on_c,
            None,
            BatchLimits {
                first: 1,
                candidates: 100,
            },
            || Ok(()),
            |_, batch| {
                names.extend(batch.into_iter().map(|result| result.name));
                Ok(true)
            },
        )
        .unwrap();

        assert_eq!(names, ["clip.mp4", "movie.MKV"]);
        assert_eq!(end, ScanEnd::Exhausted);
    }

    #[test]
    fn a_subtree_filter_keeps_only_its_folder_and_resumes_inside_it() {
        let mut index = VolumeIndex::empty('C');
        index.state = IndexState::Ready;
        assert!(index.insert_record(10, "Projects", 5, true, false));
        assert!(index.insert_record(11, "Nested", 10, true, false));
        assert!(index.insert_record(12, "a.txt", 10, false, false));
        assert!(index.insert_record(13, "outside.txt", 5, false, false));
        assert!(index.insert_record(14, "b.txt", 11, false, false));
        let scope = super::super::SubtreeScope::resolve(&index, r"C:\Projects").unwrap();
        let handles = [handle_from(index), volume('D', &["other.txt"])];
        let filter = RecordFilter::default().within(scope);

        let scan = |start, candidates| {
            let mut names = Vec::new();
            let end = visit_search_batches(
                &handles,
                ".txt",
                &filter,
                start,
                BatchLimits {
                    first: 1,
                    candidates,
                },
                || Ok(()),
                |_, batch| {
                    names.extend(batch.into_iter().map(|result| result.name));
                    Ok(true)
                },
            )
            .unwrap();
            (names, end)
        };

        let (first, end) = scan(None, 1);
        assert_eq!(first, ["a.txt"]);
        let ScanEnd::Paused(cursor) = end else {
            panic!("the candidate cap pauses the scan");
        };
        let (rest, end) = scan(Some(cursor), 100);
        assert_eq!(rest, ["b.txt"]);
        assert_eq!(end, ScanEnd::Exhausted);
    }
}
