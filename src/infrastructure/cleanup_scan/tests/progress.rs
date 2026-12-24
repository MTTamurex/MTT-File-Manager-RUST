use super::*;

#[test]
fn index_requests_use_resolved_drive_names_in_scan_order_and_preserve_review_paths() {
    let root = tempfile::tempdir().unwrap();
    let temp = root.path().join("temp");
    let dumps = root.path().join("dumps");
    std::fs::create_dir(&temp).unwrap();
    std::fs::create_dir(&dumps).unwrap();
    let original = temp.canonicalize().unwrap();
    let categories = vec![
        category_for(original.clone()),
        CleanupCategory {
            id: CleanupCategoryId::SystemTemp,
            roots: vec![root.path().join("missing")],
        },
        CleanupCategory {
            id: CleanupCategoryId::WindowsMinidumps,
            roots: vec![dumps.clone()],
        },
    ];
    let job = make_job(None, cancel_flag(), categories);
    let (review, queries) = verified_categories(&job, &mut FolderPins::new());
    assert_eq!(review[0].roots, [original]);
    assert_eq!(queries.len(), review.len());
    assert!(queries[1].is_empty());
    for (index, expected) in [(0, temp), (2, dumps)] {
        assert_eq!(queries[index].len(), 1);
        let path = &queries[index][0];
        assert!(crate::infrastructure::windows::extract_drive_letter(path).is_some());
        assert_eq!(
            path.canonicalize().unwrap(),
            expected.canonicalize().unwrap()
        );
    }
}

#[test]
fn reviewed_totals_exclude_filtered_entries_but_progress_includes_them_and_descendants() {
    let root = tempfile::tempdir().unwrap();
    let temp = root.path().join("temp");
    let dumps = root.path().join("dumps");
    let folder = temp.join("folder");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir(&dumps).unwrap();
    std::fs::write(temp.join("recent.tmp"), b"recent").unwrap();
    let file = folder.join("old.tmp");
    std::fs::write(&file, b"old").unwrap();
    let dump = dumps.join("old.dmp");
    let text = dumps.join("old.txt");
    std::fs::write(&dump, b"dump").unwrap();
    std::fs::write(&text, b"skip").unwrap();
    for path in [&file, &folder, &dump, &text] {
        backdate_file(path, 48);
    }
    let categories = vec![
        category_for(temp),
        CleanupCategory {
            id: CleanupCategoryId::WindowsMinidumps,
            roots: vec![dumps],
        },
    ];
    let job = make_job(Some(day_cutoff()), cancel_flag(), categories);
    let result = scan_all(&job).unwrap();
    assert_eq!(result.candidates.len(), 2);
    let p = job.progress.lock().unwrap();
    assert_eq!(p.category_index, Some(1));
    assert_eq!(p.category_start, 3);
    assert_eq!(p.examined, 5);
    assert_eq!((p.entries_seen, p.bytes_found), (2, 7));
}

#[test]
fn a_large_folder_reports_progress_before_its_parent_is_reviewable() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("nested");
    std::fs::create_dir(&dir).unwrap();
    for i in 0..130 {
        std::fs::write(dir.join(format!("file-{i}")), b"x").unwrap();
    }
    let job = make_job(None, cancel_flag(), vec![category_for(root.path().into())]);
    let pool = walk::scan_pool(&job.categories);
    let scan = Scan {
        job: &job,
        pool: pool.as_ref(),
    };
    let mut seen = 0;
    let result = scan.visit(
        std::fs::read_dir(&dir).unwrap(),
        Level::Children(1),
        |_, _, _| {
            seen += 1;
            let p = job.progress.lock().unwrap();
            assert!(p.examined >= seen);
            assert_eq!((p.entries_seen, p.bytes_found), (0, 0));
            if seen == 1 {
                assert!(p.examined < 130);
                job.cancel.store(true, Ordering::Relaxed);
            }
        },
    );
    assert!(matches!(result, Err(MeasureError::Unverified)));
    assert_eq!(seen, 1);
}

#[test]
fn a_full_batch_of_rejections_does_not_hide_later_entries_or_trigger_truncation() {
    let root = tempfile::tempdir().unwrap();
    for i in 0..130 {
        std::fs::write(root.path().join(format!("file-{i}.txt")), b"x").unwrap();
    }
    let category = CleanupCategory {
        id: CleanupCategoryId::WindowsMinidumps,
        roots: vec![root.path().into()],
    };
    let job = make_job(None, cancel_flag(), vec![category]);
    let result = scan_all(&job).unwrap();
    assert!(result.candidates.is_empty() && !result.truncated);
    assert_eq!(job.progress.lock().unwrap().examined, 130);
    std::fs::write(root.path().join("last.dmp"), b"x").unwrap();
    let fresh = make_job(None, cancel_flag(), job.categories.clone());
    let result = scan_all(&fresh).unwrap();
    assert!(!result.truncated);
    assert_eq!(result.candidates.len(), 1);
    assert_eq!(fresh.progress.lock().unwrap().examined, 131);
}

#[test]
fn parallel_checks_agree_with_serial_revalidation_for_hard_links_across_subtrees() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("file.tmp");
    std::fs::write(&file, b"data").unwrap();
    for i in 0..8 {
        let dir = root.path().join(format!("folder-{i}"));
        std::fs::create_dir(&dir).unwrap();
        for j in 0..8 {
            std::fs::hard_link(&file, dir.join(format!("link-{j}"))).unwrap();
        }
    }
    let job = make_job(None, cancel_flag(), vec![category_for(root.path().into())]);
    let items = scan_all(&job).unwrap().candidates;
    assert_eq!(items.len(), 9);
    assert_eq!(job.progress.lock().unwrap().examined, 73);
    for item in items {
        let metadata = std::fs::symlink_metadata(&item.path).unwrap();
        let checked = measure_entry(&item.path, &metadata, &|| false, None).unwrap();
        assert_eq!(item.metadata_stamp, checked.metadata_stamp);
        assert_eq!(item.modified_unix, checked.entry.modified_unix());
        assert_eq!(item.size, checked.size);
    }
    let _writer = std::fs::File::options().write(true).open(&file).unwrap();
    let fresh = make_job(None, cancel_flag(), job.categories.clone());
    assert!(scan_all(&fresh).unwrap().candidates.is_empty());
}

#[test]
fn a_parallel_batch_keeps_the_same_items_and_metadata_at_the_category_limit() {
    let root = tempfile::tempdir().unwrap();
    for i in 0..16 {
        let file = root.path().join(format!("file-{i}.tmp"));
        std::fs::write(&file, vec![0; i + 1]).unwrap();
        if i % 3 != 0 {
            backdate_file(&file, 48);
        }
    }
    let path = root.path();
    let category = category_for(path.into());
    let mut pins = FolderPins::new();
    pin_ancestors(path, &mut pins).unwrap();
    let collect = |pool| {
        let job = make_job(Some(day_cutoff()), cancel_flag(), vec![category.clone()]);
        let scan = Scan { job: &job, pool };
        let mut items = Vec::new();
        assert!(scan_root(scan, &category, path, &pins, 5, &mut items));
        assert_eq!(job.progress.lock().unwrap().entries_seen, 5);
        items
            .into_iter()
            .map(|c| (c.path, c.size, c.metadata_stamp))
            .collect::<Vec<_>>()
    };
    let serial = collect(None);
    let pool = walk::ScanPool::new(4).unwrap();
    assert_eq!(collect(Some(&pool)), serial);
}
