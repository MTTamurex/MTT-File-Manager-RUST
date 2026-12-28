use super::tests::{empty_index, test_volume};
use mtt_search_protocol::search_pattern::{SearchMode, SearchPattern};

#[test]
fn selected_session_volumes_share_one_page_offset_and_count() {
    let mut index = empty_index();
    index.volumes.insert('C', test_volume(&["skip.ts"], false));
    index.volumes.insert('E', test_volume(&["last.ts"], true));
    index
        .volumes
        .insert('D', test_volume(&["first.TS", "skip.tsx"], true));
    let mut filter = super::SearchFilter::default();
    filter.drives.set('D', true);
    filter.drives.set('E', true);
    let mut matcher = SearchPattern::from("*.ts").compile().unwrap();
    assert_eq!(
        index.count_matching(&mut matcher, &filter, || false),
        Ok(Some(2))
    );
    for (offset, name) in ["first.TS", "last.ts"].into_iter().enumerate() {
        let (rows, more) = index
            .search_matching(&mut matcher, &filter, offset, 1, || false)
            .unwrap()
            .unwrap();
        assert_eq!(rows[0].name, name);
        assert_eq!(more, offset == 0);
    }
}

#[test]
fn regex_session_results_apply_filters_before_paging_and_counting() {
    let mut index = empty_index();
    index.volumes.insert(
        'C',
        test_volume(&["clip.mov", "CAFÉ.mkv", "clip.mp4", "clip.mp4.bak"], true),
    );
    index.volumes.insert('D', test_volume(&["other.mp4"], true));
    let mut matcher = SearchPattern {
        text: r"\.(?=(mov|mp4|mkv)$)",
        mode: SearchMode::Regex,
    }
    .compile()
    .unwrap();
    let filter = super::SearchFilter {
        drives: 'c'.into(),
        extensions: vec!["mp4".into(), "mkv".into()],
        ..Default::default()
    };
    assert_eq!(
        index.count_matching(&mut matcher, &filter, || false),
        Ok(Some(2))
    );
    let (first, has_more) = index
        .search_matching(&mut matcher, &filter, 0, 1, || false)
        .unwrap()
        .unwrap();
    assert_eq!(first[0].name, "CAFÉ.mkv");
    assert!(has_more);
    let (second, has_more) = index
        .search_matching(&mut matcher, &filter, 1, 1, || false)
        .unwrap()
        .unwrap();
    assert_eq!(second[0].name, "clip.mp4");
    assert!(!has_more);
    assert_eq!(
        index.count_matching(&mut matcher, &filter, || true),
        Ok(None)
    );
    assert!(index
        .search_matching(&mut matcher, &filter, 0, 1, || true)
        .unwrap()
        .is_none());
}

#[test]
fn regex_session_scan_checks_cancellation_even_when_nothing_matches() {
    use std::cell::Cell;

    let names = vec!["clip.mp4"; super::QUERY_CANCELLATION_INTERVAL * 3];
    let volume = test_volume(&names, false);
    let mut matcher = SearchPattern {
        text: r"^absent$",
        mode: SearchMode::Regex,
    }
    .compile()
    .unwrap();
    let checks = Cell::new(0);
    super::visit_volume_matching(
        &volume,
        &mut matcher,
        &super::SearchFilter::default(),
        &|| {
            checks.set(checks.get() + 1);
            checks.get() >= 2
        },
        |_| panic!("the regex must not match"),
    )
    .unwrap();
    assert_eq!(checks.get(), 2);
}

#[test]
fn masks_keep_counts_pagination_and_index_parity() {
    let names = [
        "file.EXE",
        "file.com",
        "file.exe.bak",
        "fileé.exe",
        "other.txt",
        "a",
        "résumé.TXT",
    ];
    for with_index in [false, true] {
        let mut index = empty_index();
        index.volumes.insert('C', test_volume(&names, with_index));
        for (query, expected) in [
            ("*.exe;*.com", vec!["file.EXE", "file.com", "fileé.exe"]),
            (
                "*.exe;file*",
                vec!["file.EXE", "file.com", "file.exe.bak", "fileé.exe"],
            ),
            ("file?.exe", vec!["fileé.exe"]),
            ("*.missing;*.com", vec!["file.com"]),
            ("*.exe;?", vec!["file.EXE", "fileé.exe", "a"]),
            ("r?sum?.txt", vec!["résumé.TXT"]),
            ("*.exe;*", names.to_vec()),
            ("; ;", vec![]),
        ] {
            assert_eq!(
                index.count_matches(query) as usize,
                expected.len(),
                "{query}"
            );
            let (all, has_more) = index.search_page(query, 0, 100);
            assert!(!has_more);
            assert_eq!(
                all.iter()
                    .map(|item| item.name.as_str())
                    .collect::<Vec<_>>(),
                expected
            );
            for offset in 0..=expected.len() {
                let (page, has_more) = index.search_page(query, offset, 1);
                assert_eq!(
                    page.iter()
                        .map(|item| item.name.as_str())
                        .collect::<Vec<_>>(),
                    expected
                        .iter()
                        .copied()
                        .skip(offset)
                        .take(1)
                        .collect::<Vec<_>>()
                );
                assert_eq!(has_more, offset + 1 < expected.len());
            }
        }
    }
}

#[test]
fn masks_exclude_deleted_paths() {
    let mut index = empty_index();
    let mut volume = test_volume(&["file.exe", "other.com"], true);
    volume.live_paths.remove(&volume.items[0].path_key);
    index.volumes.insert('C', volume);
    assert_eq!(index.count_matches("*.exe;*.com"), 1);
    assert_eq!(index.search("*.exe;*.com", 10)[0].name, "other.com");
}
