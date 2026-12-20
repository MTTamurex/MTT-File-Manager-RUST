use super::*;
use crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry;

fn disk_source(changes: &DirectoryDirtyRegistry) -> SuggestionSource<'_> {
    SuggestionSource {
        current_items: None,
        items_revision: 0,
        directory_changes: changes,
        show_hidden: false,
    }
}

fn run_listing(f: impl FnOnce() + Send) {
    rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
        .install(f);
}

#[test]
fn directory_changes_supersede_an_unchanged_panel_until_it_refreshes() {
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path();
    let current = parent.to_str().unwrap();
    let input = parent.join("T").to_string_lossy().into_owned();
    let old = Arc::new(vec![FileEntry::from_path(parent.join("Test"), true)]);
    let fresh = Arc::new(vec![FileEntry::from_path(parent.join("Text.txt"), false)]);
    let changes = DirectoryDirtyRegistry::new();
    let mut source = SuggestionSource {
        current_items: Some(&old),
        ..disk_source(&changes)
    };
    let ctx = egui::Context::default();
    let mut state = AddressSuggestions::default();
    run_listing(|| {
        state.edit(&ctx, &input, current, source);
        state.move_selection(false);
        assert_eq!(state.path(0), parent.join("Test"));
        std::fs::create_dir(parent.join("Tools")).unwrap();
        let version = changes.mark_dirty(parent);
        assert!(changes.clear_dirty_if_version(parent, Some(version)));
        assert!(!state.poll(&ctx, &input, current, source));
        assert!(state.awaiting_target());
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Executed));
        assert!(state.poll(&ctx, &input, current, source));
        assert_eq!(state.selected, None);
        assert_eq!(state.path(0), parent.join("Tools"));
        assert!(!state.poll(&ctx, &input, current, source));

        let refined = format!("{input}o");
        state.edit(&ctx, &refined, current, source);
        assert_eq!(state.path(0), parent.join("Tools"));
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Idle));
        source.current_items = Some(&fresh);
        assert!(state.poll(&ctx, &refined, current, source));
        assert_eq!(state.len(), 0);
        state.edit(&ctx, &input, current, source);
        assert_eq!(state.path(0), parent.join("Text.txt"));
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Idle));
    });
}

#[test]
fn a_panel_already_marked_dirty_cannot_supply_the_first_completion() {
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path();
    let current = parent.to_str().unwrap();
    let input = parent.join("T").to_string_lossy().into_owned();
    let items = Arc::new(vec![FileEntry::from_path(parent.join("Test"), true)]);
    let changes = DirectoryDirtyRegistry::new();
    changes.mark_dirty(parent);
    let source = SuggestionSource {
        current_items: Some(&items),
        ..disk_source(&changes)
    };
    let ctx = egui::Context::default();
    let mut state = AddressSuggestions::default();
    run_listing(|| {
        state.edit(&ctx, &input, current, source);
        assert!(state.is_loading());
        assert_eq!(state.len(), 0);
        changes.clear_dirty(parent);
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Executed));
        assert!(state.poll(&ctx, &input, current, source));
        assert_eq!(state.len(), 0);
        assert!(!state.poll(&ctx, &input, current, source));
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Idle));
    });
}

#[test]
fn a_dirty_panel_arriving_during_a_read_stays_stale_after_acknowledgement() {
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path();
    let current = parent.to_str().unwrap();
    let input = parent.join("T").to_string_lossy().into_owned();
    let items = Arc::new(vec![FileEntry::from_path(parent.join("Test"), true)]);
    let changes = DirectoryDirtyRegistry::new();
    let mut source = disk_source(&changes);
    let ctx = egui::Context::default();
    let mut state = AddressSuggestions::default();
    run_listing(|| {
        state.edit(&ctx, &input, current, source);
        std::fs::create_dir(parent.join("Tools")).unwrap();
        source.current_items = Some(&items);
        let version = changes.mark_dirty(parent);
        assert!(!state.poll(&ctx, &input, current, source));
        assert!(changes.clear_dirty_if_version(parent, Some(version)));
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Executed));
        assert!(!state.poll(&ctx, &input, current, source));
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Executed));
        assert!(state.poll(&ctx, &input, current, source));
        assert_eq!(state.len(), 1);
        assert_eq!(state.path(0), parent.join("Tools"));
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Idle));
    });
}

#[test]
fn the_snapshot_only_suggests_direct_children_with_matching_names() {
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path();
    let mut wrong_name = FileEntry::from_path(parent.join("file.txt"), false);
    wrong_name.name = r"Test\file.txt".into();
    let mut stale = FileEntry::from_path(parent.join("Test.txt"), false);
    stale.name = "Table.txt".into();
    let items = Arc::new(vec![
        FileEntry::from_path(parent.join("Folder").join("Text.txt"), false),
        FileEntry::from_path(parent.join("Template"), true),
        wrong_name,
        stale,
    ]);
    let changes = DirectoryDirtyRegistry::new();
    let source = SuggestionSource {
        current_items: Some(&items),
        ..disk_source(&changes)
    };
    let mut state = AddressSuggestions::default();
    state.edit(
        &egui::Context::default(),
        &parent.join("T").to_string_lossy(),
        parent.to_str().unwrap(),
        source,
    );
    assert_eq!(state.len(), 1);
    assert_eq!(state.path(0), parent.join("Template"));
}

#[test]
fn cancelling_a_queued_sort_releases_the_old_panel_before_the_worker_runs() {
    let items = Arc::new(vec![FileEntry::from_path(r"C:\Test".into(), true); 1025]);
    let changes = DirectoryDirtyRegistry::new();
    let source = SuggestionSource {
        current_items: Some(&items),
        ..disk_source(&changes)
    };
    let mut state = AddressSuggestions::default();
    run_listing(|| {
        state.edit(&egui::Context::default(), r"C:\T", r"C:\", source);
        assert!(state.is_loading());
        let queued = Arc::downgrade(&state.listing);
        state.dismiss();
        assert!(queued.upgrade().is_none());
        assert_eq!(Arc::strong_count(&items), 1);
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Executed));
        assert!(!state.is_loading());
    });
}

#[test]
fn a_failed_read_can_recover_on_the_next_edit_without_continuous_retries() {
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path().join("Folder");
    let mut input = parent.join("T").to_string_lossy().into_owned();
    let ctx = egui::Context::default();
    let mut state = AddressSuggestions::default();
    let changes = DirectoryDirtyRegistry::new();
    let source = disk_source(&changes);
    run_listing(|| {
        state.edit(&ctx, &input, r"C:\", source);
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Executed));
        state.poll(&ctx, &input, r"C:\", source);
        assert!(!state.is_loading());
        assert!(!state.poll(&ctx, &input, r"C:\", source));
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Idle));
        std::fs::create_dir_all(parent.join("Test")).unwrap();
        input.push('e');
        state.edit(&ctx, &input, r"C:\", source);
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Executed));
        assert!(state.poll(&ctx, &input, r"C:\", source));
        assert_eq!(state.len(), 1);
        assert_eq!(state.get(0).name, "Test");
    });
}

#[test]
fn a_folder_snapshot_can_recover_a_failed_read_without_more_typing() {
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path().join("Folder");
    let input = parent.join("T").to_string_lossy().into_owned();
    let current = parent.to_str().unwrap();
    let ctx = egui::Context::default();
    let mut state = AddressSuggestions::default();
    let changes = DirectoryDirtyRegistry::new();
    let mut source = disk_source(&changes);
    let items = Arc::new(vec![FileEntry::from_path(parent.join("Test"), true)]);
    run_listing(|| {
        state.edit(&ctx, &input, current, source);
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Executed));
        state.poll(&ctx, &input, current, source);
        assert_eq!(state.len(), 0);
        source.current_items = Some(&items);
        assert!(state.poll(&ctx, &input, current, source));
        assert_eq!(state.get(0).name, "Test");
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Idle));
    });
}

#[test]
fn a_change_acknowledged_between_two_frames_invalidates_the_disk_result() {
    for (spelling, pending) in [("Folder", false), ("Folder", true), ("folder", false)] {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("Folder");
        std::fs::create_dir(&parent).unwrap();
        let input = parent.join("T").to_string_lossy().into_owned();
        let ctx = egui::Context::default();
        let mut state = AddressSuggestions::default();
        let changes = DirectoryDirtyRegistry::new();
        let source = disk_source(&changes);
        run_listing(|| {
            state.edit(&ctx, &input, r"C:\", source);
            assert_eq!(rayon::yield_now(), Some(rayon::Yield::Executed));
            if !pending {
                assert!(state.poll(&ctx, &input, r"C:\", source));
            }
            std::fs::create_dir(parent.join("Test")).unwrap();
            let path = temp.path().join(spelling);
            let version = changes.mark_dirty(&path);
            assert!(changes.clear_dirty_if_version(&path, Some(version)));
            assert!(!state.poll(&ctx, &input, r"C:\", source));
            assert!(state.is_loading(), "{spelling}, pending={pending}");
            assert_eq!(rayon::yield_now(), Some(rayon::Yield::Executed));
            assert!(state.poll(&ctx, &input, r"C:\", source));
            assert_eq!(state.len(), 1);
            assert_eq!(state.get(0).name, "Test");
            assert!(!state.poll(&ctx, &input, r"C:\", source));
            assert_eq!(rayon::yield_now(), Some(rayon::Yield::Idle));
        });
    }
}

#[test]
fn an_archive_named_folder_and_an_empty_archive_keep_their_filesystem_types() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("Test.zip");
    let archive = temp.path().join("Table.zip");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(&archive, b"").unwrap();
    let items = Arc::new(vec![
        FileEntry::from_path(archive.clone(), true),
        FileEntry::from_path(folder.clone(), true),
    ]);
    let source = SuggestionSource {
        current_items: Some(&items),
        items_revision: 1,
        directory_changes: &Default::default(),
        show_hidden: false,
    };
    let mut state = AddressSuggestions::default();
    let ctx = egui::Context::default();
    let current = temp.path().to_str().unwrap();
    let mut input = temp.path().join("T").to_string_lossy().into_owned();
    run_listing(|| {
        assert!(state.edit(&ctx, &input, current, source));
        assert!(state.is_loading(), "type probes must run off the UI thread");
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Executed));
        assert!(state.poll(&ctx, &input, current, source));
    });
    assert_eq!(state.len(), 2);
    assert_eq!(state.path(0), folder);
    assert!(state.get(0).is_dir);
    assert_eq!(state.path(1), archive);
    assert!(!state.get(1).is_dir);
    state.complete(&mut input);
    assert_eq!(input, format!("{}\\", folder.display()));
}
