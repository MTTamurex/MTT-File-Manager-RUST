//! In-memory compatibility tests; no processes, pipes, ACL edits or disk access.
//! These characterize cursor pagination, not a new metadata access policy.

use mtt_search_protocol::{SearchCursor, SEARCH_INDEX_BUSY};

use super::page_collector::AuthorizedPageCollector;
use super::{file_index, parent_dir_of, AuthorizedSearchPage, CLIENT_CONNECTION_CHECK_INTERVAL};
use crate::file_index::{BatchLimits, DirSecurity, IndexState, RecordFilter, ScanEnd, VolumeIndex};
use crate::volume_indices::{handle_from, VolumeIndexHandle};

const ROOT_FRN: u64 = 5;

fn result(frn: u64, name: &str, parent: &str) -> file_index::SearchResult {
    file_index::SearchResult {
        frn,
        parent_security: DirSecurity {
            generation: 1,
            access_epoch: 1,
            frn: ROOT_FRN,
            id: None,
        },
        match_error: None,
        name: name.to_owned(),
        full_path: format!(r"{parent}\{name}"),
        is_dir: false,
        size: 42,
    }
}

#[test]
fn a_regex_error_in_a_page_is_reported_only_for_an_authorized_parent() {
    use mtt_search_protocol::search_pattern::{SearchMode, SearchPattern, REGEX_MATCH_FAILED};

    let mut index = VolumeIndex::empty('C');
    index.state = IndexState::Ready;
    assert!(index.insert_record(20, "Data", ROOT_FRN, true, false));
    assert!(index.insert_record(21, "aa1", 20, false, false));
    assert!(index.insert_record(22, "Restricted", ROOT_FRN, true, false));
    let expensive_name = format!("{}x", "a".repeat(64));
    assert!(index.insert_record(23, &expensive_name, 22, false, false));

    let handles = [handle_from(index)];
    let pattern = SearchPattern {
        text: r"(*NO_AUTO_POSSESS)^(a+)+\d$",
        mode: SearchMode::Regex,
    };
    let scan = |allow_restricted| {
        let mut collector = AuthorizedPageCollector::new(10);
        let end = file_index::visit_search_batches(
            &handles,
            pattern,
            &RecordFilter::default(),
            None,
            BatchLimits {
                first: 10,
                candidates: 10,
            },
            || Ok(()),
            |drive, batch| {
                collector.visit(
                    drive,
                    batch,
                    |dir, _| allow_restricted || dir == r"C:\Data",
                    |_| false,
                    |_| Ok(true),
                )
            },
        )?;
        collector.finish(end, None)
    };
    let page = scan(false).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].name, "aa1");
    assert!(page.next_cursor.is_none());
    assert!(matches!(scan(true), Err(error) if error == REGEX_MATCH_FAILED));
}

/// Run one in-memory batch through the collector, as a scan of drive C
/// that ends after it.
fn collect(
    items: Vec<file_index::SearchResult>,
    limit: usize,
    mut parent_authorized: impl FnMut(&str) -> bool,
    path_authorized: impl FnMut(&str) -> bool,
    should_continue: impl FnMut(usize) -> Result<bool, String>,
) -> Result<AuthorizedSearchPage, String> {
    let mut collector = AuthorizedPageCollector::new(limit);
    let visited_all = collector.visit(
        'C',
        items,
        |parent, _| parent_authorized(parent),
        path_authorized,
        should_continue,
    )?;
    let end = if visited_all {
        ScanEnd::Exhausted
    } else {
        ScanEnd::VisitorStopped
    };
    collector.finish(end, None)
}

/// Files named `skip*` go into a `Hidden` directory, the rest into `Shown`.
fn volume(drive: char, names: &[&str]) -> VolumeIndexHandle {
    let mut index = VolumeIndex::empty(drive);
    index.state = IndexState::Ready;
    assert!(index.insert_record(1_000, "Hidden", ROOT_FRN, true, false));
    assert!(index.insert_record(1_001, "Shown", ROOT_FRN, true, false));
    for (position, name) in names.iter().enumerate() {
        let parent = if name.starts_with("skip") {
            1_000
        } else {
            1_001
        };
        assert!(index.insert_record(position as u64 + 10, name, parent, false, false));
    }
    handle_from(index)
}

fn scan_page(
    handles: &[VolumeIndexHandle],
    cursor: Option<SearchCursor>,
    limit: usize,
) -> AuthorizedSearchPage {
    let mut collector = AuthorizedPageCollector::new(limit);
    let end = file_index::visit_search_batches(
        handles,
        ".txt",
        &RecordFilter::default(),
        cursor,
        BatchLimits {
            first: 1,
            candidates: 100,
        },
        || Ok(()),
        |drive, batch| {
            collector.visit(
                drive,
                batch,
                |parent, _| !parent.ends_with("Hidden"),
                |_| true,
                |_| Ok(true),
            )
        },
    )
    .unwrap();
    collector.finish(end, cursor).unwrap()
}

#[test]
fn first_page_stops_preparing_candidates_after_its_authorized_lookahead() {
    let mut index = VolumeIndex::empty('C');
    index.state = IndexState::Ready;
    for frn in 10..=2_009 {
        assert!(index.insert_record(frn, &format!("file{frn}.txt"), ROOT_FRN, false, false));
    }
    let handle = handle_from(index);
    let mut collector = AuthorizedPageCollector::new(500);
    let mut prepared = 0;

    let end = file_index::visit_search_batches(
        std::slice::from_ref(&handle),
        ".txt",
        &RecordFilter::default(),
        None,
        BatchLimits {
            first: 501,
            candidates: 32_768,
        },
        || Ok(()),
        |drive, batch| {
            assert!(
                handle.try_write().is_some(),
                "authorization holds the index lock"
            );
            prepared += batch.len();
            collector.visit(drive, batch, |_, _| true, |_| true, |_| Ok(true))
        },
    )
    .unwrap();
    let page = collector.finish(end, None).unwrap();

    assert_eq!(prepared, 501);
    assert_eq!(page.items.len(), 500);
    assert_eq!(page.items[499].name, "file509.txt");
    assert_eq!(
        page.next_cursor,
        Some(SearchCursor {
            drive: 'C',
            after_frn: 509
        })
    );
}

#[test]
fn cursor_pages_skip_denied_candidates_across_batches_and_volumes() {
    let volumes = [
        volume('C', &["skip0.txt", "skip1.txt", "first.txt"]),
        volume('D', &["skip2.txt", "second.txt", "third.txt"]),
    ];

    let first = scan_page(&volumes, None, 2);
    let names: Vec<_> = first.items.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(names, ["first.txt", "second.txt"]);
    assert!(first.next_cursor.is_some());

    let second = scan_page(&volumes, first.next_cursor, 2);
    let names: Vec<_> = second.items.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(names, ["third.txt"]);
    assert_eq!(second.next_cursor, None);
}

#[test]
fn the_parent_directory_check_receives_its_security_id() {
    let mut index = VolumeIndex::empty('C');
    index.state = IndexState::Ready;
    index.volume_serial = 0x1234;
    assert!(index.insert_record(20, "Data", ROOT_FRN, true, false));
    assert!(index.insert_record(21, "file.txt", 20, false, false));
    assert!(index.insert_record(22, "top.txt", ROOT_FRN, false, false));
    index.dir_security_ids.insert(20, 7);
    let handle = handle_from(index);
    let mut seen: Vec<(String, DirSecurity)> = Vec::new();
    let mut collector = AuthorizedPageCollector::new(10);

    file_index::visit_search_batches(
        std::slice::from_ref(&handle),
        ".txt",
        &RecordFilter::default(),
        None,
        BatchLimits {
            first: 10,
            candidates: 100,
        },
        || Ok(()),
        |drive, batch| {
            collector.visit(
                drive,
                batch,
                |parent, security| {
                    seen.push((parent.to_owned(), security));
                    true
                },
                |_| true,
                |_| Ok(true),
            )
        },
    )
    .unwrap();

    assert_eq!(
        seen,
        [
            (r"C:\Data".to_owned(), handle.read().dir_security(20)),
            (r"C:\".to_owned(), handle.read().dir_security(ROOT_FRN)),
        ]
    );
    assert_eq!(seen[0].1.id, Some(7));
    assert_eq!(seen[1].1.id, None);
}

#[test]
fn denied_candidates_do_not_consume_page_capacity() {
    let page = collect(
        vec![
            result(1, "file.txt", r"C:\Restricted"),
            result(2, "first.txt", r"C:\Data"),
            result(3, "file.txt", r"C:\Restricted"),
            result(4, "second.txt", r"C:\Data"),
        ],
        2,
        |parent| parent == r"C:\Data",
        |_| panic!("parent authorization should handle these paths"),
        |_| Ok(true),
    )
    .unwrap();

    let names: Vec<_> = page.items.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(names, ["first.txt", "second.txt"]);
    assert_eq!(page.items[0].size, 42);
    assert_eq!(page.next_cursor, None);
}

#[test]
fn denied_candidates_after_a_full_page_do_not_claim_another_page() {
    let page = collect(
        vec![
            result(1, "file.txt", r"C:\Data"),
            result(2, "file.txt", r"C:\Restricted"),
        ],
        1,
        |parent| parent == r"C:\Data",
        |_| false,
        |_| Ok(true),
    )
    .unwrap();

    assert_eq!(page.items.len(), 1);
    assert_eq!(page.next_cursor, None);
}

#[test]
fn another_visible_candidate_starts_the_next_page_after_the_last_shown() {
    let page = collect(
        vec![
            result(7, "first.txt", r"C:\Data"),
            result(8, "second.txt", r"C:\Data"),
        ],
        1,
        |_| true,
        |_| false,
        |_| Ok(true),
    )
    .unwrap();

    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].name, "first.txt");
    assert_eq!(
        page.next_cursor,
        Some(SearchCursor {
            drive: 'C',
            after_frn: 7
        })
    );
}

#[test]
fn a_paused_scan_without_visible_items_still_advances() {
    let mut collector = AuthorizedPageCollector::new(10);
    assert!(collector
        .visit(
            'C',
            vec![result(3, "file.txt", r"C:\Restricted")],
            |_, _| false,
            |_| false,
            |_| Ok(true),
        )
        .unwrap());
    let paused_at = SearchCursor {
        drive: 'C',
        after_frn: 90,
    };

    let page = collector.finish(ScanEnd::Paused(paused_at), None).unwrap();

    assert!(page.items.is_empty());
    assert_eq!(page.next_cursor, Some(paused_at));
}

#[test]
fn a_request_without_progress_is_reported_as_busy() {
    let start = SearchCursor {
        drive: 'C',
        after_frn: 90,
    };
    let page = AuthorizedPageCollector::new(10).finish(ScanEnd::Paused(start), Some(start));
    assert!(matches!(page, Err(error) if error == SEARCH_INDEX_BUSY));
}

#[test]
fn deadline_keeps_collected_results_and_stops_authorization_work() {
    let candidate_count = CLIENT_CONNECTION_CHECK_INTERVAL * 2;
    let items = (0..candidate_count)
        .map(|index| result(index as u64, &format!("file{index}.txt"), r"C:\Data"))
        .collect();
    let mut authorized = 0;
    let page = collect(
        items,
        candidate_count,
        |_| {
            authorized += 1;
            true
        },
        |_| false,
        |index| Ok(index < CLIENT_CONNECTION_CHECK_INTERVAL),
    )
    .unwrap();

    assert_eq!(authorized, CLIENT_CONNECTION_CHECK_INTERVAL);
    assert_eq!(page.items.len(), CLIENT_CONNECTION_CHECK_INTERVAL);
    assert_eq!(
        page.next_cursor,
        Some(SearchCursor {
            drive: 'C',
            after_frn: CLIENT_CONNECTION_CHECK_INTERVAL as u64 - 1
        })
    );
}

#[test]
fn disconnected_client_stops_before_filesystem_authorization() {
    let response = collect(
        vec![result(1, "file.txt", r"C:\Data")],
        10,
        |_| panic!("disconnected client must not trigger parent checks"),
        |_| panic!("disconnected client must not trigger access checks"),
        |_| Err("Client disconnected".to_owned()),
    );

    assert!(matches!(response, Err(error) if error == "Client disconnected"));
}

#[test]
fn disconnected_client_does_not_receive_a_partially_collected_page() {
    let candidate_count = CLIENT_CONNECTION_CHECK_INTERVAL * 2;
    let items = (0..candidate_count)
        .map(|index| result(index as u64, &format!("file{index}.txt"), r"C:\Data"))
        .collect();
    let mut authorized = 0;
    let response = collect(
        items,
        candidate_count,
        |_| {
            authorized += 1;
            true
        },
        |_| false,
        |index| {
            if index == 0 {
                Ok(true)
            } else {
                Err("Client disconnected".to_owned())
            }
        },
    );

    assert_eq!(authorized, CLIENT_CONNECTION_CHECK_INTERVAL);
    assert!(matches!(response, Err(error) if error == "Client disconnected"));
}

#[test]
fn candidate_without_parent_uses_exact_path_authorization() {
    for allowed in [false, true] {
        let mut checked_paths = Vec::new();
        let page = collect(
            vec![result(1, "file.txt", "")],
            1,
            |_| panic!("a path without a parent needs exact-path authorization"),
            |path| {
                checked_paths.push(path.to_owned());
                allowed
            },
            |_| Ok(true),
        )
        .unwrap();

        assert_eq!(checked_paths, vec![r"\file.txt".to_owned()]);
        assert_eq!(page.items.len(), usize::from(allowed));
        assert_eq!(page.next_cursor, None);
    }
}

#[test]
fn drive_root_parent_keeps_its_separator() {
    assert_eq!(parent_dir_of(r"C:\file.txt"), Some(r"C:\"));
    assert_eq!(parent_dir_of(r"C:\Data\file.txt"), Some(r"C:\Data"));
    assert_eq!(parent_dir_of("file.txt"), None);
}
