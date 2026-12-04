use super::*;

fn item(index: usize) -> SearchResultItem {
    SearchResultItem {
        name: format!("file{index}.txt"),
        full_path: format!(r"C:\Folder\file{index}.txt"),
        is_dir: false,
        size: 0,
    }
}

/// A service with `total` matches that answers each request with up to
/// `limit` of them; `fail_at` makes that request (0-based) fail.
fn fake_service(
    total: usize,
    fail_at: Option<usize>,
) -> impl FnMut(Option<SearchCursor>, u32) -> Result<Option<SearchPage>, String> {
    let mut request = 0;
    move |cursor, limit| {
        if fail_at == Some(request) {
            return Err("pipe broken".into());
        }
        request += 1;
        let start = cursor.map_or(0, |cursor| cursor.after_frn as usize);
        let end = (start + limit as usize).min(total);
        Ok(Some(SearchPage {
            items: (start..end).map(item).collect(),
            next_cursor: (end < total).then_some(SearchCursor {
                drive: 'C',
                after_frn: end as u64,
            }),
        }))
    }
}

fn collect(
    fetch: impl FnMut(Option<SearchCursor>, u32) -> Result<Option<SearchPage>, String>,
    cancelled: impl Fn() -> bool,
) -> (Vec<usize>, IndexEnd) {
    let mut sizes = Vec::new();
    let end = service_pages(fetch, &cancelled, |items| sizes.push(items.len()));
    (sizes, end)
}

#[test]
fn the_first_page_is_small_and_later_pages_grow() {
    let (sizes, end) = collect(fake_service(3_000, None), || false);
    assert_eq!(sizes, [100, 400, 1_000, 1_000, 500]);
    assert!(matches!(end, IndexEnd::Done { truncated: false }));
}

#[test]
fn stops_at_the_result_limit() {
    let (sizes, end) = collect(fake_service(SUBTREE_SEARCH_LIMIT + 5, None), || false);
    assert_eq!(sizes.iter().sum::<usize>(), SUBTREE_SEARCH_LIMIT);
    assert!(matches!(end, IndexEnd::Done { truncated: true }));
}

#[test]
fn a_failing_first_page_falls_back_to_enumeration() {
    let (sizes, end) = collect(fake_service(500, Some(0)), || false);
    assert!(sizes.is_empty());
    assert!(matches!(end, IndexEnd::Unavailable));
}

#[test]
fn a_failure_after_results_keeps_them() {
    let (sizes, end) = collect(fake_service(3_000, Some(1)), || false);
    assert_eq!(sizes, [100]);
    assert!(matches!(end, IndexEnd::Done { truncated: false }));
}

#[test]
fn an_empty_paused_page_does_not_grow_the_next_one() {
    let mut first = true;
    let mut service = fake_service(1_000, None);
    let fetch = move |cursor, limit| {
        if std::mem::take(&mut first) {
            // The service paused at its time budget before finding anything.
            return Ok(Some(SearchPage {
                items: Vec::new(),
                next_cursor: Some(SearchCursor {
                    drive: 'C',
                    after_frn: 0,
                }),
            }));
        }
        service(cursor, limit)
    };
    let (sizes, _) = collect(fetch, || false);
    assert_eq!(sizes, [100, 400, 500]);
}

#[test]
fn cancellation_stops_after_the_current_page() {
    let (sizes, end) = collect(fake_service(3_000, None), || true);
    assert_eq!(sizes, [100]);
    assert!(matches!(end, IndexEnd::Cancelled));
}
