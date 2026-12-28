use super::*;
use mtt_search_protocol::search_pattern::SearchMode;
use std::time::Duration;

fn page_request(limit: usize, deadline: Instant) -> PageRequest {
    PageRequest { limit, deadline }
}

#[test]
#[ignore = "requires the isolated PDF file-list fixture"]
fn everything_pdf_suffix_completes_in_one_scan_slice() {
    assert_regex_results(r"\.pdf$", &["guide.PDF", "reference.PdF", "report.pdf"]);
}

#[test]
#[ignore = "requires the isolated parenthesized-names file-list fixture"]
fn everything_parenthesized_digits_complete_in_one_scan_slice() {
    let copies = [
        "copy (42).txt",
        "copy (\u{0664}\u{0662}).txt",
        "copy (\u{1d7da}).txt",
    ];
    assert_regex_results(r"\(\d+\)", &copies);
    let mut with_pdf = copies.to_vec();
    with_pdf.push("report.pdf");
    assert_regex_results(r"\(\d+\)|\.pdf$", &with_pdf);
}

fn assert_regex_results(text: &str, expected: &[&str]) {
    let name = std::env::var("MTT_TEST_EVERYTHING_INSTANCE").unwrap();
    let instance =
        transport::test_instance(&name, Instant::now() + batch_timeout(SearchMode::Regex)).unwrap();
    let pattern = SearchPattern {
        text,
        mode: SearchMode::Regex,
    };
    let page = search_instance(
        instance,
        pattern,
        &Filters::default(),
        None,
        page_request(10, Instant::now() + Duration::from_secs(3)),
        || false,
    )
    .unwrap();
    assert!(page.next.is_none(), "{text} still needs another scan");
    let mut names: Vec<_> = page.items.iter().map(|item| item.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, expected);
}

#[test]
#[ignore = "requires the isolated Everything fixture with 1500 matching files"]
fn everything_text_collects_matches_across_ipc_batches() {
    let name = std::env::var("MTT_TEST_EVERYTHING_INSTANCE").unwrap();
    let deadline = || Instant::now() + Duration::from_secs(3);
    let instance = transport::test_instance(&name, deadline()).unwrap();
    let first = |text, filters: &Filters, limit| {
        search_instance(
            instance,
            SearchPattern::from(text),
            filters,
            None,
            page_request(limit, deadline()),
            || false,
        )
        .unwrap()
    };
    let started = Instant::now();
    let complete = first("batch match", &Filters::default(), 2_000);
    eprintln!("all 1500 matches: {:?}", started.elapsed());
    assert_eq!(complete.items.len(), 1500);
    assert!(complete.next.is_none());
    for (index, item) in complete.items.iter().enumerate() {
        assert_eq!(item.name, format!("batch match {index:04}.txt"));
    }

    let filter = Filters {
        file: SearchFilter {
            is_dir: Some(false),
            min_size: Some(32),
            max_size: Some(32),
            ..SearchFilter::default()
        },
        tags: None,
        created: (None, None),
    };
    let started = Instant::now();
    let filtered = first("*", &filter, 10_000);
    eprintln!("all 750 size-filtered matches: {:?}", started.elapsed());
    assert_eq!(filtered.items.len(), 750);
    assert!(filtered.items.iter().all(|item| item.size == 32));
    assert!(filtered.next.is_none());

    let dates = Filters {
        created: (Some(1), None),
        ..Filters::default()
    };
    let dated = first("batch match", &dates, 10_000);
    assert_eq!(dated.items.len(), 1500);
    assert!(dated.next.is_none());
    let out_of_range = Filters {
        created: (None, Some(0)),
        ..Filters::default()
    };
    assert!(first("batch match", &out_of_range, 10_000).items.is_empty());

    let capped = first("batch match", &Filters::default(), 100);
    assert_eq!(capped.items.len(), 100);
    assert_eq!(capped.next.unwrap().raw_offset, 99);

    let last = complete.items.last().unwrap();
    let tag_key =
        crate::domain::file_tag::normalize_tag_path_key(std::path::Path::new(&last.full_path));
    let tagged = Filters {
        tags: Some(TagFilter {
            selection: GlobalSearchTagFilter::Selected(vec![7]),
            assignments: Arc::new(FxHashMap::from_iter([(tag_key, vec![7])])),
            epoch: 0,
            paths: Arc::default(),
        }),
        ..Filters::default()
    };
    assert_eq!(first("*", &tagged, 1).items[0].name, last.name);

    use std::cell::Cell;
    let checks = Cell::new(0);
    let cancelled = search_instance(
        instance,
        SearchPattern::from("batch match"),
        &Filters::default(),
        None,
        page_request(10_000, deadline()),
        || {
            checks.set(checks.get() + 1);
            checks.get() > 400
        },
    );
    assert!(matches!(cancelled, Err(Interrupted::Cancelled)));
}

#[test]
#[ignore = "requires an isolated EFU with known.bin and unknown.bin"]
fn everything_size_prefilter_keeps_unindexed_sizes_and_matches_the_drive() {
    let name = std::env::var("MTT_TEST_EVERYTHING_INSTANCE").unwrap();
    let deadline = || Instant::now() + Duration::from_secs(3);
    let instance = transport::test_instance(&name, deadline()).unwrap();
    let run = |filters: &Filters| {
        search_instance(
            instance,
            SearchPattern::from("*.bin"),
            filters,
            None,
            page_request(10, deadline()),
            || false,
        )
        .unwrap()
    };
    let all = run(&Filters::default());
    assert_eq!(all.items.len(), 2);
    let drive = all.items[0].full_path.chars().next().unwrap();
    let filters = Filters {
        file: SearchFilter {
            min_size: Some(32),
            max_size: Some(32),
            drives: drive.into(),
            is_dir: Some(false),
            extensions: vec!["bin".into()],
        },
        ..Filters::default()
    };
    let filtered = run(&filters);
    assert_eq!(filtered.items.len(), 2);
    assert!(filtered.items.iter().all(|item| item.size == 32));
}

#[test]
#[ignore = "requires the isolated Everything file-list and restricted files fixture"]
fn everything_portable_fixture_pages_filters_and_regex() {
    let name = std::env::var("MTT_TEST_EVERYTHING_INSTANCE").unwrap();
    let deadline = || Instant::now() + Duration::from_secs(4);
    let instance = transport::test_instance(&name, deadline()).unwrap();
    let filter = Filters::default();
    let run = |pattern, mut cursor, limit| loop {
        let page = search_instance(
            instance,
            pattern,
            &filter,
            cursor,
            page_request(limit, deadline()),
            || false,
        )
        .unwrap();
        if !page.items.is_empty() || page.next.is_none() {
            break page;
        }
        cursor = page.next;
    };
    let pattern = SearchPattern::from("*.txt;*.bin");
    let first = run(pattern, None, 1);
    assert_eq!(first.items[0].name, "blocked.txt");
    let cursor = first.next.unwrap();
    let second = run(pattern, Some(cursor.clone()), 1);
    assert_eq!(second.items[0].name, "copy-file-file.txt");
    let third = run(pattern, second.next, 1);
    // Everything still lists this entry; search does not re-stat indexed paths.
    assert_eq!(third.items[0].name, "missing.txt");
    let fourth = run(pattern, third.next, 1);
    assert_eq!(fourth.items[0].name, "other.bin");
    let fifth = run(pattern, fourth.next, 1);
    assert_eq!(fifth.items[0].name, "secured.bin");
    assert_eq!(fifth.items[0].size, 128);
    assert!(fifth.next.is_none());
    let mut shifted_cursor = cursor;
    shifted_cursor.anchor = OsString::from(r"C:\Fixture\renamed.txt");
    assert!(matches!(
        search_instance(
            instance,
            pattern,
            &filter,
            Some(shifted_cursor),
            page_request(1, deadline()),
            || false
        ),
        Err(Interrupted::Unavailable(Unavailable::IndexChanged))
    ));
    let regex = SearchPattern {
        text: r"\.txt$",
        mode: SearchMode::Regex,
    };
    let elapsed_slice = search_instance(
        instance,
        regex,
        &filter,
        None,
        page_request(10, Instant::now()),
        || false,
    )
    .unwrap();
    assert_eq!(elapsed_slice.items[0].name, "blocked.txt");
    assert!(elapsed_slice.next.is_some());
    let regex = run(regex, elapsed_slice.next, 10);
    assert_eq!(regex.items.len(), 2);
    assert_eq!(regex.items[0].name, "copy-file-file.txt");
    assert_eq!(regex.items[1].name, "missing.txt");
    let only_bin = Filters {
        file: SearchFilter {
            extensions: vec!["bin".into()],
            max_size: Some(100),
            ..SearchFilter::default()
        },
        tags: None,
        created: (None, None),
    };
    let filtered = search_instance(
        instance,
        pattern,
        &only_bin,
        None,
        page_request(10, deadline()),
        || false,
    )
    .unwrap();
    assert_eq!(filtered.items.len(), 1);
    assert_eq!(filtered.items[0].name, "other.bin");
    assert_eq!(filtered.items[0].size, 0);
    let indexed_size = Filters {
        file: SearchFilter {
            min_size: Some(128),
            max_size: Some(128),
            ..SearchFilter::default()
        },
        tags: None,
        created: (None, None),
    };
    let filtered = search_instance(
        instance,
        pattern,
        &indexed_size,
        None,
        page_request(10, deadline()),
        || false,
    )
    .unwrap();
    assert_eq!(filtered.items.len(), 1);
    assert_eq!(filtered.items[0].name, "secured.bin");
    let tag_key = crate::domain::file_tag::normalize_tag_path_key(std::path::Path::new(
        &fourth.items[0].full_path,
    ));
    let tagged = Filters {
        file: SearchFilter::default(),
        tags: Some(TagFilter {
            selection: GlobalSearchTagFilter::Selected(vec![7]),
            assignments: Arc::new(FxHashMap::from_iter([(tag_key, vec![7])])),
            epoch: 0,
            paths: Arc::default(),
        }),
        created: (None, None),
    };
    let page = search_instance(
        instance,
        SearchPattern {
            text: r"\.",
            mode: SearchMode::Regex,
        },
        &tagged,
        None,
        page_request(2, deadline()),
        || false,
    )
    .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].name, "other.bin");
    assert!(page.next.is_none());
    let malformed = SearchPattern {
        text: "[",
        mode: SearchMode::Regex,
    };
    assert!(run(malformed, None, 10).items.is_empty());
    assert!(run(SearchPattern::from("no-such-match"), None, 10)
        .items
        .is_empty());
}

#[test]
#[ignore = "requires an isolated Everything instance monitoring a synthetic folder"]
fn everything_live_rename_invalidates_the_previous_page_boundary() {
    let name = std::env::var("MTT_TEST_EVERYTHING_INSTANCE").unwrap();
    let folder = std::path::PathBuf::from(std::env::var_os("MTT_TEST_EVERYTHING_FOLDER").unwrap());
    let instance =
        transport::test_instance(&name, Instant::now() + batch_timeout(SearchMode::Text)).unwrap();
    let pattern = SearchPattern::from("q?.txt");
    let run = |cursor| {
        search_instance(
            instance,
            pattern,
            &Filters::default(),
            cursor,
            page_request(1, Instant::now() + batch_timeout(SearchMode::Text)),
            || false,
        )
    };
    let first = run(None).unwrap();
    assert_eq!(first.items[0].name, "qa.txt");
    let cursor = first.next.unwrap();

    std::fs::rename(folder.join("qa.txt"), folder.join("qz.txt")).unwrap();
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        match run(Some(cursor.clone())) {
            Err(Interrupted::Unavailable(Unavailable::IndexChanged)) => break,
            Ok(_) if Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            Ok(_) => panic!("the renamed entry still validates the old page boundary"),
            Err(error) => panic!("unexpected IPC error: {error:?}"),
        }
    }
    let replacement = run(None).unwrap();
    assert_eq!(replacement.items[0].name, "qb.txt");
    let second = run(replacement.next).unwrap();
    assert_eq!(second.items[0].name, "qc.txt");
}
