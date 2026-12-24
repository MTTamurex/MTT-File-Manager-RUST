use super::*;

#[test]
fn any_age_includes_new_files_and_folders_regardless_of_their_timestamps() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("nested.tmp"), b"abc").unwrap();
    let fresh = root.path().join("fresh.tmp");
    std::fs::write(&fresh, b"x").unwrap();
    // A timestamp ahead of the clock must not turn "Any age" into "before now".
    let future = SystemTime::now() + Duration::from_secs(HOUR);
    std::fs::File::options()
        .write(true)
        .open(&fresh)
        .unwrap()
        .set_modified(future)
        .unwrap();
    let job = make_job(None, cancel_flag(), vec![category_for(root.path().into())]);
    let items = scan_all(&job).unwrap().candidates;
    assert_eq!(items.len(), 2);
    assert!(items
        .iter()
        .any(|c| c.path == fresh && !c.is_dir && c.size == 1));
    assert!(items
        .iter()
        .any(|c| c.path == folder && c.is_dir && c.size == 3));
    let progress = job.progress.lock().unwrap();
    assert_eq!((progress.entries_seen, progress.bytes_found), (2, 4));
}

#[test]
fn review_uses_each_items_modification_time_but_age_also_checks_creation_and_children() {
    let root = tempfile::tempdir().unwrap();
    let copied = root.path().join("copied.tmp");
    let folder = root.path().join("folder");
    std::fs::write(&copied, b"data").unwrap();
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("recent.tmp"), b"data").unwrap();
    let old = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    std::fs::File::options()
        .write(true)
        .open(&copied)
        .unwrap()
        .set_modified(old)
        .unwrap();
    backdate_file(&folder, 48);
    let categories = vec![category_for(root.path().into())];
    let bounded = make_job(Some(day_cutoff()), cancel_flag(), categories.clone());
    assert!(scan_all(&bounded).unwrap().candidates.is_empty());
    let any = make_job(None, cancel_flag(), categories);
    let items = scan_all(&any).unwrap().candidates;
    assert_eq!(items.len(), 2);
    for item in items {
        let modified = item.path.metadata().unwrap().modified().unwrap();
        assert_eq!(
            item.modified_unix,
            modified.duration_since(UNIX_EPOCH).unwrap().as_secs(),
            "wrong date for {}",
            item.file_name()
        );
    }
}

#[test]
fn the_three_age_choices_work_across_all_roots_of_a_category() {
    let root = tempfile::tempdir().unwrap();
    let mut category = CleanupCategory {
        id: CleanupCategoryId::DevelopmentCaches,
        roots: Vec::new(),
    };
    for (name, age) in [("first", 0), ("second", 48), ("third", 192)] {
        let dir = root.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("file.tmp");
        std::fs::write(&file, b"abc").unwrap();
        backdate_file(&file, age);
        category.roots.push(dir);
    }
    for (cutoff, expected) in [
        (None, 3),
        (Some(day_cutoff()), 2),
        (Some(now_unix() - 168 * HOUR), 1),
    ] {
        let job = make_job(cutoff, cancel_flag(), vec![category.clone()]);
        let items = scan_all(&job).unwrap().candidates;
        assert_eq!(items.len(), expected);
        assert!(items.iter().all(|c| c.category_id == category.id));
    }
}

#[test]
fn minidumps_accept_only_first_level_dmp_files_including_uppercase() {
    let root = tempfile::tempdir().unwrap();
    for name in ["one.dmp", "two.DMP", "other.txt", "file.dmp.bak", "dmp"] {
        std::fs::write(root.path().join(name), b"x").unwrap();
    }
    let folder = root.path().join("folder.dmp");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("hidden.dmp"), b"x").unwrap();
    let category = CleanupCategory {
        id: CleanupCategoryId::WindowsMinidumps,
        roots: vec![root.path().into()],
    };
    let job = make_job(None, cancel_flag(), vec![category]);
    let items = scan_all(&job).unwrap().candidates;
    assert_eq!(items.len(), 2);
    assert!(items.iter().any(|item| item.path.ends_with("one.dmp")));
    assert!(items.iter().any(|item| item.path.ends_with("two.DMP")));
}

#[test]
fn any_age_still_requires_the_whole_folder_to_fit_the_depth_limit() {
    let root = tempfile::tempdir().unwrap();
    let mut nested = root.path().join("folder");
    std::fs::create_dir(&nested).unwrap();
    for _ in 0..16 {
        // Exercise nested parallel batches all the way to the depth limit.
        std::fs::write(nested.join("sibling.tmp"), b"x").unwrap();
        nested.push("sub");
        std::fs::create_dir(&nested).unwrap();
    }
    std::fs::write(nested.join("file.tmp"), b"data").unwrap();
    let job = make_job(None, cancel_flag(), vec![category_for(root.path().into())]);
    let items = scan_all(&job).unwrap().candidates;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].size, 20);
    let folder = &items[0].path;
    let metadata = std::fs::symlink_metadata(folder).unwrap();
    let verified = measure_entry(folder, &metadata, &|| false, None).unwrap();
    assert_eq!(items[0].metadata_stamp, verified.metadata_stamp);
    drop(verified);

    std::fs::create_dir(nested.join("deeper")).unwrap();
    assert!(scan_all(&job).unwrap().candidates.is_empty());
}

#[test]
fn a_locked_descendant_excludes_the_whole_folder_but_not_its_siblings() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("folder");
    let nested = folder.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    let locked = nested.join("locked.tmp");
    let other = root.path().join("other.tmp");
    std::fs::write(&locked, b"locked").unwrap();
    std::fs::write(&other, b"free").unwrap();
    for path in [&locked, &other, &nested, &folder] {
        backdate_file(path, 48);
    }
    let _holder = std::fs::File::options()
        .read(true)
        .share_mode(1)
        .open(&locked)
        .unwrap();
    for cutoff in [None, Some(day_cutoff())] {
        let job = make_job(
            cutoff,
            cancel_flag(),
            vec![category_for(root.path().into())],
        );
        let items = scan_all(&job).unwrap().candidates;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].path, other);
        assert_eq!(job.progress.lock().unwrap().bytes_found, 4);
    }
}

#[test]
fn redirected_temp_cannot_select_or_bypass_an_opt_in_root() {
    let root = tempfile::tempdir().unwrap();
    let dumps = root.path().join("dumps");
    let nested = dumps.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    let dump = dumps.join("file.dmp");
    for path in [&dump, &dumps.join("notes.txt"), &nested.join("hidden.dmp")] {
        std::fs::write(path, b"data").unwrap();
    }
    let category = CleanupCategory {
        id: CleanupCategoryId::WindowsMinidumps,
        roots: vec![dumps.clone()],
    };
    for temp in [
        dumps.clone(),
        root.path().into(),
        nested,
        root.path().join("DUMPS"),
    ] {
        let job = make_job(
            None,
            cancel_flag(),
            vec![category_for(temp), category.clone()],
        );
        let items = scan_all(&job).unwrap().candidates;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].category_id, CleanupCategoryId::WindowsMinidumps);
        assert_eq!(items[0].path, dump);
        assert_eq!(job.progress.lock().unwrap().bytes_found, 4);
    }
}

#[test]
fn a_missing_download_cache_does_not_make_its_parent_a_safe_temp_root() {
    let root = tempfile::tempdir().unwrap();
    let parent = root.path().join("npm-cache");
    std::fs::create_dir(&parent).unwrap();
    let config = parent.join("config");
    std::fs::write(&config, b"keep").unwrap();
    backdate_file(&config, 48);
    let downloads = CleanupCategory {
        id: CleanupCategoryId::DevelopmentCaches,
        roots: vec![parent.join("_cacache")],
    };
    for cutoff in [None, Some(day_cutoff())] {
        let categories = vec![category_for(parent.clone()), downloads.clone()];
        let job = make_job(cutoff, cancel_flag(), categories);
        assert!(scan_all(&job).unwrap().candidates.is_empty());
    }
}

#[test]
fn coincident_user_and_system_temp_roots_count_each_item_once() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("file.tmp"), b"x").unwrap();
    let user = category_for(root.path().into());
    let system = CleanupCategory {
        id: CleanupCategoryId::SystemTemp,
        roots: user.roots.clone(),
    };
    let job = make_job(None, cancel_flag(), vec![user, system]);
    let items = scan_all(&job).unwrap().candidates;
    assert_eq!(items.len(), 1);
    assert_eq!(job.progress.lock().unwrap().entries_seen, 1);
}

#[test]
fn scan_and_deletion_agree_on_the_reserved_home_shortcut() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("~"), b"data").unwrap();
    std::fs::write(root.path().join("~temp"), b"data").unwrap();
    let job = make_job(None, cancel_flag(), vec![category_for(root.path().into())]);
    let items = scan_all(&job).unwrap().candidates;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].path, root.path().join("~temp"));
}

#[test]
fn a_temp_root_with_a_trailing_separator_still_scans_its_direct_children() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("file.tmp");
    std::fs::write(&path, b"data").unwrap();
    let job = make_job(
        None,
        cancel_flag(),
        vec![category_for(root.path().join(""))],
    );
    let items = scan_all(&job).unwrap().candidates;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].path, path);
}

#[test]
fn truncation_requires_an_extra_eligible_item_across_roots() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    std::fs::write(first.path().join("one.dmp"), b"one").unwrap();
    std::fs::write(second.path().join("other.txt"), b"other").unwrap();
    let category = CleanupCategory {
        id: CleanupCategoryId::WindowsMinidumps,
        roots: vec![first.path().into(), second.path().into()],
    };
    let job = make_job(None, cancel_flag(), vec![category.clone()]);
    let mut items = Vec::new();
    let scan = Scan {
        job: &job,
        pool: None,
    };
    let mut pins = FolderPins::new();
    pin_ancestors(first.path(), &mut pins).unwrap();
    pin_ancestors(second.path(), &mut pins).unwrap();
    let mut truncated = |path: &Path| scan_root(scan, &category, path, &pins, 1, &mut items);
    assert!(!truncated(first.path()));
    assert!(!truncated(second.path()));
    std::fs::write(second.path().join("two.dmp"), b"two").unwrap();
    assert!(truncated(second.path()));
    assert_eq!(items.len(), 1);
    let progress = job.progress.lock().unwrap();
    assert_eq!((progress.entries_seen, progress.bytes_found), (1, 3));
}

#[test]
fn any_age_skips_a_writer_even_when_it_allows_delete_sharing() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("active.tmp");
    let writer = std::fs::File::create(&path).unwrap();
    let job = make_job(None, cancel_flag(), vec![category_for(root.path().into())]);
    assert!(scan_all(&job).unwrap().candidates.is_empty());
    drop(writer);
    assert_eq!(scan_all(&job).unwrap().candidates.len(), 1);
}

#[test]
fn any_age_rejects_junction_roots_and_parents_containing_junctions() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("target");
    let cache = root.path().join("cache");
    let folder = cache.join("folder");
    std::fs::create_dir(&target).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(target.join("file.tmp"), b"keep").unwrap();
    let link = folder.join("link");
    let made = std::process::Command::new("cmd")
        .args(["/D", "/C", "mklink", "/J"])
        .arg(&link)
        .arg(&target)
        .output()
        .unwrap();
    assert!(made.status.success());
    let job = make_job(
        None,
        cancel_flag(),
        vec![category_for(link), category_for(cache)],
    );
    assert!(scan_all(&job).unwrap().candidates.is_empty());
}
