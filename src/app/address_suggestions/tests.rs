use super::*;

impl AddressSuggestions {
    /// Let toolbar tests control exactly which frame receives a folder listing.
    pub(crate) fn delay_listing(&mut self) -> impl FnOnce() {
        let (tx, rx) = mpsc::channel();
        self.remember_target();
        let entries = std::mem::take(&mut self.entries);
        self.matches.clear();
        self.pending = Some(rx);
        move || {
            // Cancelling the edit can drop the receiver before the worker finishes.
            let _ = tx.send(Some(entries));
        }
    }
}

#[test]
fn leaving_a_share_rejects_its_late_listing_even_if_the_editor_text_is_unchanged() {
    let ctx = egui::Context::default();
    let source = SuggestionSource {
        current_items: None,
        items_revision: 0,
        directory_changes: &DirectoryDirtyRegistry::new(),
        show_hidden: false,
    };
    let input = r"\\server\share\Folder\T";
    let mut state = AddressSuggestions {
        input: input.into(),
        parent: r"\\server\share\Folder".into(),
        entries: vec![Candidate::new("Test".into(), true)],
        ..Default::default()
    };
    let finish = state.delay_listing();
    finish();
    assert!(!state.poll(&ctx, input, r"\\server\other", source));
    assert_eq!(state.len(), 0);
    assert!(!state.is_loading());
    assert!(!state.poll(&ctx, input, r"C:\", source));
}

#[test]
fn a_new_component_in_the_same_directory_starts_with_all_candidates() {
    let ctx = egui::Context::default();
    let items = Arc::new(vec![
        FileEntry::from_path(r"C:\.folder".into(), true),
        FileEntry::from_path(r"C:\Test".into(), true),
    ]);
    let source = SuggestionSource {
        current_items: Some(&items),
        items_revision: 1,
        directory_changes: &DirectoryDirtyRegistry::new(),
        show_hidden: false,
    };
    let mut state = AddressSuggestions::default();
    state.edit(&ctx, r"C:\.", r"C:\", source);
    assert_eq!(state.get(0).name, ".folder");
    state.edit(&ctx, r"C:\.\T", r"C:\", source);
    assert_eq!(state.len(), 1);
    assert_eq!(state.get(0).name, "Test");
}

#[test]
fn typing_below_a_completed_folder_keeps_its_percent_signs_literal() {
    let ctx = egui::Context::default();
    let parent = r"C:\Folder%OS%";
    let root = Arc::new(vec![FileEntry::from_path(parent.into(), true)]);
    let children = Arc::new(vec![FileEntry::from_path(
        Path::new(parent).join("file.txt"),
        false,
    )]);
    let mut source = SuggestionSource {
        current_items: Some(&root),
        items_revision: 1,
        directory_changes: &DirectoryDirtyRegistry::new(),
        show_hidden: false,
    };
    let mut state = AddressSuggestions::default();
    let mut input = r"C:\Fo".to_string();
    state.edit(&ctx, &input, r"C:\", source);
    state.complete(&mut input);
    source.current_items = Some(&children);
    for ch in ['f', 'i'] {
        input.push(ch);
        state.edit(&ctx, &input, parent, source);
        assert_eq!(state.len(), 1);
        assert_eq!(state.path(0), Path::new(parent).join("file.txt"));
    }
    // Correcting a typo must not reinterpret the already completed directory.
    assert!(!state.edit(&ctx, &format!("{input}?"), parent, source));
    assert_eq!(state.len(), 0);
    state.edit(&ctx, &input, parent, source);
    assert_eq!(state.len(), 1);
    state.dismiss();
    assert_eq!(state.expand_input(&input), input);
}

#[test]
fn a_prefix_ending_in_sigma_still_matches_a_longer_name() {
    let mut state = AddressSuggestions {
        entries: vec![
            Candidate::new("ΔΟΣ".into(), true),
            Candidate::new("ΔΟΣΗ".into(), true),
        ],
        ..Default::default()
    };
    state.filter("ΔΟΣ", false);
    assert_eq!(state.len(), 2);
    state.filter("ΔΟΣΗ", true);
    assert_eq!(state.len(), 1);
    assert_eq!(state.get(0).name, "ΔΟΣΗ");
}

#[test]
fn hides_hidden_entries_and_sorts_naturally_with_folders_first() {
    let mut hidden = FileEntry::from_path(r"C:\Test".into(), true);
    hidden.is_hidden = true;
    let items = [
        FileEntry::from_path(r"C:\Test.txt".into(), false),
        FileEntry::from_path(r"C:\Test10".into(), true),
        FileEntry::from_path(r"C:\Test2".into(), true),
        hidden,
    ];
    let parent = Path::new(r"C:\");
    let visible = listing::snapshot_candidates(parent, &items, false);
    assert_eq!(
        visible
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["Test2", "Test10", "Test.txt"]
    );
    assert_eq!(listing::snapshot_candidates(parent, &items, true).len(), 4);
}

#[test]
fn late_results_use_the_latest_prefix_and_do_not_survive_a_parent_change() {
    let ctx = egui::Context::default();
    let items = Arc::default();
    let source = SuggestionSource {
        current_items: Some(&items),
        items_revision: 1,
        directory_changes: &DirectoryDirtyRegistry::new(),
        show_hidden: false,
    };
    let (tx, rx) = mpsc::channel();
    let parent = Path::new(r"C:\");
    let mut state = AddressSuggestions {
        parent: parent.into(),
        listing: Arc::new(ListingKey::new(parent, source.for_folder(parent, r"D:\"))),
        pending: Some(rx),
        ..Default::default()
    };
    state.edit(&ctx, r"C:\á", r"D:\", source);
    state.edit(&ctx, r"C:\ár", r"D:\", source);
    tx.send(Some(vec![
        Candidate::new("Árvore".into(), true),
        Candidate::new("Água".into(), true),
        Candidate::new("Outra Árvore".into(), true),
    ]))
    .unwrap();
    assert!(state.poll(&ctx, r"C:\ár", r"D:\", source));
    assert_eq!(state.len(), 1);
    assert_eq!(state.get(0).name, "Árvore");
    state.edit(&ctx, r"C:\", r"D:\", source);
    assert_eq!(state.len(), 0);
    state.edit(&ctx, r"C:\Á", r"D:\", source);
    assert_eq!(state.len(), 2);
    assert!(state.pending.is_none());

    let (stale_tx, stale_rx) = mpsc::channel();
    state.pending = Some(stale_rx);
    state.edit(&ctx, r"D:\A", r"D:\", source);
    assert!(stale_tx
        .send(Some(vec![Candidate::new("Another".into(), true)]))
        .is_err());
    assert_eq!(state.len(), 0);
}

#[test]
fn a_new_listing_supersedes_pending_results_for_the_same_folder() {
    let ctx = egui::Context::default();
    let (tx, rx) = mpsc::channel();
    let mut state = AddressSuggestions {
        parent: r"C:\".into(),
        input: r"C:\T".into(),
        pending: Some(rx),
        ..Default::default()
    };
    tx.send(Some(vec![Candidate::new("Test".into(), false)]))
        .unwrap();
    let mut hidden = FileEntry::from_path(r"C:\Tools".into(), true);
    hidden.is_hidden = true;
    let items = Arc::new(vec![
        hidden,
        FileEntry::from_path(r"C:\Text.txt".into(), false),
    ]);
    let mut source = SuggestionSource {
        current_items: Some(&items),
        items_revision: 2,
        directory_changes: &DirectoryDirtyRegistry::new(),
        show_hidden: false,
    };
    state.listing = Arc::new(ListingKey::new(
        &state.parent,
        SuggestionSource {
            items_revision: 1,
            ..source
        },
    ));
    assert!(state.poll(&ctx, r"C:\T", r"C:\", source));
    assert_eq!(state.len(), 1);
    assert_eq!(state.get(0).name, "Text.txt");
    assert!(!state.poll(&ctx, r"C:\T", r"C:\", source));
    source.show_hidden = true;
    assert!(state.poll(&ctx, r"C:\T", r"C:\", source));
    assert_eq!(state.len(), 2);
    assert_eq!(state.get(0).name, "Tools");
}

#[test]
fn switching_between_folder_snapshots_with_equal_revisions_refreshes_suggestions() {
    let ctx = egui::Context::default();
    let first = Arc::new(vec![FileEntry::from_path(r"C:\Test".into(), true)]);
    let second = Arc::new(vec![FileEntry::from_path(r"C:\Tools".into(), true)]);
    let mut source = SuggestionSource {
        current_items: Some(&first),
        items_revision: 1,
        directory_changes: &DirectoryDirtyRegistry::new(),
        show_hidden: false,
    };
    let mut state = AddressSuggestions::default();
    state.edit(&ctx, r"C:\T", r"C:\", source);
    state.move_selection(false);
    source.current_items = Some(&second);
    assert!(state.poll(&ctx, r"C:\T", r"C:\", source));
    assert_eq!(state.get(0).name, "Tools");
    assert_eq!(state.selected, None);
}

#[test]
fn rapid_revisions_do_not_queue_multiple_copies_of_a_large_folder() {
    let ctx = egui::Context::default();
    let items = Arc::new(vec![FileEntry::from_path(r"C:\Test".into(), true); 1025]);
    let latest = Arc::new(vec![
        FileEntry::from_path(r"C:\Template".into(), true);
        1025
    ]);
    let mut source = SuggestionSource {
        current_items: Some(&items),
        items_revision: 1,
        directory_changes: &DirectoryDirtyRegistry::new(),
        show_hidden: false,
    };
    let mut state = AddressSuggestions::default();
    // Keep the first sort queued until all revisions have been observed.
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    pool.install(|| {
        state.edit(&ctx, r"C:\T", r"C:\", source);
        for revision in 2..=5 {
            source.items_revision = revision;
            assert!(!state.poll(&ctx, r"C:\T", r"C:\", source));
        }
        state.edit(&ctx, r"C:\Te", r"C:\", source);
        assert!(state.is_loading());
        assert_eq!(Arc::strong_count(&items), 1);

        // Run the original and replacement sorts one at a time on this worker.
        source.current_items = Some(&latest);
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Executed));
        assert!(!state.poll(&ctx, r"C:\Te", r"C:\", source));
        assert_eq!(state.len(), 0);
        assert_eq!(Arc::strong_count(&latest), 1);
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Executed));
        assert!(state.poll(&ctx, r"C:\Te", r"C:\", source));
        assert_eq!(state.get(0).name, "Template");
        assert!(!state.is_loading());
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Idle));
    });
}

#[test]
fn disk_invalidations_share_one_pending_read_and_never_reuse_its_stale_result() {
    let ctx = egui::Context::default();
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("Tools")).unwrap();
    let input = temp.path().join("T").to_string_lossy().into_owned();
    let source = SuggestionSource {
        current_items: None,
        items_revision: 0,
        directory_changes: &DirectoryDirtyRegistry::new(),
        show_hidden: false,
    };
    let mut state = AddressSuggestions {
        parent: temp.path().into(),
        listing: Arc::new(ListingKey::new(temp.path(), source)),
        input: input.clone(),
        entries: vec![Candidate::new("Test".into(), true)],
        ..Default::default()
    };
    let finish = state.delay_listing();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    pool.install(|| {
        for _ in 0..3 {
            source.directory_changes.mark_dirty(temp.path());
            assert!(!state.poll(&ctx, &input, r"C:\", source));
        }
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Idle));
        // Another panel can clear the dirty mark before our first read finishes.
        source.directory_changes.clear_dirty(temp.path());
        finish();
        assert!(!state.poll(&ctx, &input, r"C:\", source));
        assert_eq!(state.len(), 0);
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Executed));
        assert!(state.poll(&ctx, &input, r"C:\", source));
        assert_eq!(state.len(), 1);
        assert_eq!(state.get(0).name, "Tools");
        assert_eq!(rayon::yield_now(), Some(rayon::Yield::Idle));
    });
}

#[test]
fn disk_suggestions_reload_only_when_the_typed_folder_is_invalidated() {
    let ctx = egui::Context::default();
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("T").to_string_lossy().into_owned();
    let items = Arc::default();
    let mut source = SuggestionSource {
        current_items: Some(&items),
        items_revision: 1,
        directory_changes: &DirectoryDirtyRegistry::new(),
        show_hidden: false,
    };
    let mut state = AddressSuggestions {
        parent: temp.path().into(),
        listing: Arc::new(ListingKey::new(
            temp.path(),
            source.for_folder(temp.path(), r"C:\"),
        )),
        input: input.clone(),
        entries: vec![Candidate::new("Test".into(), true)],
        matches: vec![0],
        ..Default::default()
    };
    source.items_revision += 1;
    source.directory_changes.mark_dirty(Path::new(r"C:\"));
    assert!(!state.poll(&ctx, &input, r"C:\", source));
    assert_eq!(state.get(0).name, "Test");
    assert!(state.pending.is_none());

    std::fs::create_dir(temp.path().join("Tools")).unwrap();
    source.directory_changes.mark_dirty(temp.path());
    state.poll(&ctx, &input, r"C:\", source);
    let entries = match state.pending.take() {
        Some(rx) => rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
            .unwrap(),
        None => state.entries,
    };
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "Tools");
}

#[test]
fn enumerating_another_directory_only_includes_its_direct_children() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("Folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("nested.txt"), b"").unwrap();
    std::fs::write(temp.path().join("archive.ZIP"), b"").unwrap();
    std::fs::write(temp.path().join("file.txt"), b"").unwrap();
    let entries = listing::disk_candidates(temp.path(), false).unwrap();
    assert_eq!(entries.len(), 3);
    assert!(entries[0].is_dir);
    assert_eq!(entries[0].name, "Folder");
    assert!(!entries[1].is_dir);
    assert_eq!(entries[1].name, "archive.ZIP");
    assert!(!entries[2].is_dir);
    assert_eq!(entries[2].name, "file.txt");
}
