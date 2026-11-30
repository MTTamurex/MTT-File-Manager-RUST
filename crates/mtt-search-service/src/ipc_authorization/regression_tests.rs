//! In-memory compatibility tests; no processes, pipes, ACL edits or disk access.
//! These characterize cursor pagination, not a new metadata access policy.

use mtt_search_protocol::{SearchCursor, SEARCH_INDEX_BUSY};

use super::page_collector::AuthorizedPageCollector;
use super::{file_index, parent_dir_of, AuthorizedSearchPage, CLIENT_CONNECTION_CHECK_INTERVAL};
use crate::file_index::{IndexState, ScanEnd, VolumeIndex};
use crate::volume_indices::{handle_from, VolumeIndexHandle};

fn result(frn: u64, name: &str, parent: &str) -> file_index::SearchResult {
    file_index::SearchResult {
        frn,
        name: name.to_owned(),
        full_path: format!(r"{parent}\{name}"),
        is_dir: false,
        size: 42,
    }
}

/// Run one in-memory batch through the collector, as a scan of drive C
/// that ends after it.
fn collect(
    items: Vec<file_index::SearchResult>,
    limit: usize,
    path_exists: impl FnMut(&str) -> bool,
    parent_authorized: impl FnMut(&str) -> bool,
    path_authorized: impl FnMut(&str) -> bool,
    should_continue: impl FnMut(usize) -> Result<bool, String>,
) -> Result<AuthorizedSearchPage, String> {
    let mut collector = AuthorizedPageCollector::new(limit);
    let visited_all = collector.visit(
        'C',
        items,
        path_exists,
        parent_authorized,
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

fn volume(drive: char, names: &[&str]) -> VolumeIndexHandle {
    let mut index = VolumeIndex::empty(drive);
    index.state = IndexState::Ready;
    for (position, name) in names.iter().enumerate() {
        assert!(index.insert_record(position as u64 + 10, name, 5, false, false));
    }
    handle_from(index)
}

fn scan_page(
    handles: &[VolumeIndexHandle],
    cursor: Option<SearchCursor>,
    limit: usize,
    visible: impl Fn(&str) -> bool,
) -> AuthorizedSearchPage {
    let mut collector = AuthorizedPageCollector::new(limit);
    let end = file_index::visit_search_batches(
        handles,
        ".txt",
        cursor,
        1,
        100,
        || Ok(()),
        |drive, batch| collector.visit(drive, batch, &visible, |_| true, |_| true, |_| Ok(true)),
    )
    .unwrap();
    collector.finish(end, cursor).unwrap()
}

#[test]
fn first_page_stops_preparing_candidates_after_its_authorized_lookahead() {
    let mut index = VolumeIndex::empty('C');
    index.state = IndexState::Ready;
    for frn in 10..=2_009 {
        assert!(index.insert_record(frn, &format!("file{frn}.txt"), 5, false, false));
    }
    let handle = handle_from(index);
    let mut collector = AuthorizedPageCollector::new(500);
    let mut prepared = 0;

    let end = file_index::visit_search_batches(
        std::slice::from_ref(&handle),
        ".txt",
        None,
        501,
        32_768,
        || Ok(()),
        |drive, batch| {
            assert!(
                handle.try_write().is_some(),
                "authorization holds the index lock"
            );
            prepared += batch.len();
            collector.visit(drive, batch, |_| true, |_| true, |_| true, |_| Ok(true))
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
    let visible = |path: &str| !path.contains("skip");

    let first = scan_page(&volumes, None, 2, visible);
    let names: Vec<_> = first.items.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(names, ["first.txt", "second.txt"]);
    assert!(first.next_cursor.is_some());

    let second = scan_page(&volumes, first.next_cursor, 2, visible);
    let names: Vec<_> = second.items.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(names, ["third.txt"]);
    assert_eq!(second.next_cursor, None);
}

#[test]
fn denied_parents_skip_the_existence_check() {
    let mut checked_paths = Vec::new();
    let page = collect(
        vec![
            result(1, "file.txt", r"C:\Restricted"),
            result(2, "file.txt", r"C:\Data"),
        ],
        10,
        |path| {
            checked_paths.push(path.to_owned());
            true
        },
        |parent| parent == r"C:\Data",
        |_| panic!("parent authorization should handle these paths"),
        |_| Ok(true),
    )
    .unwrap();

    assert_eq!(page.items.len(), 1);
    assert_eq!(checked_paths, [r"C:\Data\file.txt"]);
}

#[test]
fn missing_paths_are_not_shown() {
    let page = collect(
        vec![
            result(1, "file.txt", r"C:\A"),
            result(2, "file.txt", r"C:\B"),
        ],
        10,
        |path| path != r"C:\A\file.txt",
        |_| true,
        |_| true,
        |_| Ok(true),
    )
    .unwrap();

    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].full_path, r"C:\B\file.txt");
    assert_eq!(page.next_cursor, None);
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
        |_| true,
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
        |_| true,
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
            |_| true,
            |_| false,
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
    let mut checked = 0;
    let mut authorized = 0;
    let page = collect(
        items,
        candidate_count,
        |_| {
            checked += 1;
            true
        },
        |_| {
            authorized += 1;
            true
        },
        |_| false,
        |index| Ok(index < CLIENT_CONNECTION_CHECK_INTERVAL),
    )
    .unwrap();

    assert_eq!(checked, CLIENT_CONNECTION_CHECK_INTERVAL);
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
        |_| panic!("disconnected client must not trigger path checks"),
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
    let mut checked = 0;
    let response = collect(
        items,
        candidate_count,
        |_| {
            checked += 1;
            true
        },
        |_| true,
        |_| false,
        |index| {
            if index == 0 {
                Ok(true)
            } else {
                Err("Client disconnected".to_owned())
            }
        },
    );

    assert_eq!(checked, CLIENT_CONNECTION_CHECK_INTERVAL);
    assert!(matches!(response, Err(error) if error == "Client disconnected"));
}

#[test]
fn candidate_without_parent_uses_exact_path_authorization() {
    for allowed in [false, true] {
        let mut checked_paths = Vec::new();
        let page = collect(
            vec![file_index::SearchResult {
                frn: 1,
                name: "file.txt".to_owned(),
                full_path: "file.txt".to_owned(),
                is_dir: false,
                size: 42,
            }],
            1,
            |_| true,
            |_| panic!("a path without a parent needs exact-path authorization"),
            |path| {
                checked_paths.push(path.to_owned());
                allowed
            },
            |_| Ok(true),
        )
        .unwrap();

        assert_eq!(checked_paths, vec!["file.txt".to_owned()]);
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
