//! One pass over the index that groups matches by parent directory, so a
//! count needs one access check per directory instead of per file.

use std::collections::HashMap;
use std::time::Instant;

use super::parallel_scan::{ParallelEnd, ParallelText};
use super::query_matcher::QueryMatcher;
use super::record_filter::RecordFilter;
use super::IndexState;
use crate::path_resolver;
use crate::volume_indices::VolumeIndexHandle;
use mtt_search_protocol::search_pattern::SearchMode;

/// Records examined per read-lock hold.
const CHUNK_RECORDS: usize = 131_072;
const PROGRESS_CHECK_INTERVAL: usize = 4_096;
const ROOT_FRN: u64 = 5;

/// The directory a record's path shows as its parent (the root for
/// top-level records).
fn parent_key(frn: u64, parent_ref: u64) -> u64 {
    match parent_ref {
        0 => ROOT_FRN,
        parent if parent == frn => ROOT_FRN,
        parent => parent,
    }
}

/// Matches whose primary parent is the directory at `path`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ParentMatches {
    pub path: String,
    pub security: Option<super::DirSecurity>,
    pub count: u32,
    pub match_error: Option<&'static str>,
}

/// Visit match counts per parent directory, volume by volume, in chunks
/// that each hold the read lock briefly. The visitor runs without the lock.
/// Returns `false` when the deadline (or a lock busy until then) stopped the
/// scan, so the visited counts are only a lower bound.
pub(crate) fn visit_match_parents<'a>(
    handles: &[VolumeIndexHandle],
    query: impl Into<mtt_search_protocol::search_pattern::SearchPattern<'a>>,
    filter: &RecordFilter,
    deadline: Instant,
    mut check_connection: impl FnMut() -> Result<(), String>,
    mut visit: impl FnMut(Vec<ParentMatches>) -> Result<(), String>,
) -> Result<bool, String> {
    let pattern = query.into();
    let Some(mut matcher) = QueryMatcher::new(pattern)? else {
        return Ok(true);
    };
    let mut parallel = (pattern.mode == SearchMode::Text)
        .then(|| ParallelText::new(pattern.text))
        .flatten();
    let _active_operation = crate::memory_trim::begin_active_operation("count");
    let check_interval = matcher.progress_check_interval(PROGRESS_CHECK_INTERVAL);
    let regex = matches!(matcher, QueryMatcher::Regex(_));

    for handle in handles {
        let mut after = None;
        let mut dir_paths = HashMap::new();
        loop {
            check_connection()?;
            if Instant::now() >= deadline {
                return Ok(false);
            }
            let (matches, volume_done) = {
                let Some(index) = handle.try_read_until(deadline) else {
                    return Ok(false);
                };
                if !matches!(index.state, IndexState::Ready)
                    || filter.skips_volume(index.drive_letter)
                {
                    break;
                }

                let mut counts: HashMap<u64, (u32, Option<&'static str>)> = HashMap::new();
                let mut volume_done = true;
                if let Some(parallel) = parallel.as_mut() {
                    // One wave per lock hold.
                    let end = parallel.scan(
                        &index,
                        filter,
                        after,
                        || Ok(false),
                        |found, last| {
                            for (frn, record) in found {
                                if frn != ROOT_FRN {
                                    let (count, _) = counts
                                        .entry(parent_key(frn, record.parent_ref))
                                        .or_default();
                                    *count = count.saturating_add(1);
                                }
                            }
                            after = last.or(after);
                            Ok(true)
                        },
                    )?;
                    volume_done = end == ParallelEnd::Completed;
                } else {
                    for (examined, (&frn, record)) in
                        index.records.iter_sorted_after(after).enumerate()
                    {
                        if examined == CHUNK_RECORDS {
                            volume_done = false;
                            break;
                        }
                        let check_connection_now =
                            examined != 0 && examined.is_multiple_of(check_interval);
                        if check_connection_now {
                            check_connection()?;
                        }
                        if (regex || check_connection_now) && Instant::now() >= deadline {
                            return Ok(false);
                        }
                        after = Some(frn);
                        if frn == ROOT_FRN {
                            continue;
                        }
                        let name = index.names.get(record.name_ref());
                        let result = matcher.matches(name, || {
                            filter.accepts(name, record.is_dir(), record.size, index.sizes_loaded)
                        });
                        if result == Ok(false) {
                            continue;
                        }
                        let (count, match_error) = counts
                            .entry(parent_key(frn, record.parent_ref))
                            .or_default();
                        match result {
                            Ok(_) => *count = count.saturating_add(1),
                            Err(error) => *match_error = Some(error),
                        }
                    }
                }

                let matches = counts
                    .into_iter()
                    .filter_map(|(parent, (count, match_error))| {
                        path_resolver::resolve_parent_dir_cached(parent, &index, &mut dir_paths)
                            .map(|path| ParentMatches {
                                path,
                                security: index
                                    .dir_security_ids
                                    .get(&parent)
                                    .map(|&id| (index.volume_serial, id)),
                                count,
                                match_error,
                            })
                    })
                    .collect::<Vec<_>>();
                (matches, volume_done)
            };
            if !matches.is_empty() {
                visit(matches)?;
            }
            if volume_done {
                break;
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_index::VolumeIndex;
    use crate::volume_indices::handle_from;

    #[test]
    fn matches_are_grouped_by_the_parent_directory_their_paths_show() {
        let mut index = VolumeIndex::empty('C');
        index.state = IndexState::Ready;
        assert!(index.insert_record(20, "Data", ROOT_FRN, true, false));
        assert!(index.insert_record(21, "one.txt", 20, false, false));
        assert!(index.insert_record(22, "two.txt", 20, false, false));
        assert!(index.insert_record(23, "other.bin", 20, false, false));
        assert!(index.insert_record(24, "root.txt", ROOT_FRN, false, false));
        index.volume_serial = 0x1234;
        index.dir_security_ids.insert(20, 7);
        let handle = handle_from(index);

        let mut seen = Vec::new();
        let complete = visit_match_parents(
            std::slice::from_ref(&handle),
            ".txt",
            &RecordFilter::default(),
            Instant::now() + std::time::Duration::from_secs(5),
            || Ok(()),
            |matches| {
                seen.extend(matches);
                Ok(())
            },
        )
        .unwrap();
        seen.sort_by(|a, b| a.path.cmp(&b.path));

        assert!(complete);
        assert_eq!(
            seen,
            [
                ParentMatches {
                    path: r"C:\".into(),
                    security: None,
                    count: 1,
                    match_error: None,
                },
                ParentMatches {
                    path: r"C:\Data".into(),
                    security: Some((0x1234, 7)),
                    count: 2,
                    match_error: None,
                },
            ]
        );
    }

    #[test]
    fn a_past_deadline_reports_an_incomplete_count() {
        let mut index = VolumeIndex::empty('C');
        index.state = IndexState::Ready;
        assert!(index.insert_record(20, "one.txt", ROOT_FRN, false, false));

        let complete = visit_match_parents(
            &[handle_from(index)],
            ".txt",
            &RecordFilter::default(),
            Instant::now(),
            || Ok(()),
            |_| panic!("nothing is counted after the deadline"),
        )
        .unwrap();

        assert!(!complete);
    }
}
