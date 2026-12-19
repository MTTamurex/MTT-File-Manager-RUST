use super::*;

impl AddressSuggestions {
    /// Let toolbar tests control exactly which frame receives a folder listing.
    pub(crate) fn delay_listing(&mut self) -> impl FnOnce() {
        let (tx, rx) = mpsc::channel();
        let entries = std::mem::take(&mut self.entries);
        self.matches.clear();
        self.pending = Some(rx);
        move || tx.send(entries).unwrap()
    }
}

#[test]
fn resolves_the_typed_parent_and_preserves_the_last_component() {
    for input in [r"C:\Folder\Te", "C:/Folder/Te"] {
        let (folder, prefix) = split_path(input, r"D:\").unwrap();
        assert_eq!(folder, Path::new(r"C:\Folder"));
        assert_eq!(prefix, "Te");
    }
    assert_eq!(split_path(r"C:\", r"D:\").unwrap().1, "");
    assert_eq!(
        split_path(r"C:\Folder\file name", r"D:\").unwrap().1,
        "file name"
    );
    for input in [
        "",
        "T",
        r"relative\T",
        "::computer::",
        r"\\server\share\F",
        r"\\.\C:\F",
    ] {
        assert!(split_path(input, r"C:\").is_none());
    }
    assert!(split_path(r"\\server\share\F", r"\\server\share\Folder").is_some());
    assert!(split_path(r"\\server\other\F", r"\\server\share\Folder").is_none());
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
    let visible = candidates(Some(&items), Path::new(r"C:\"), false);
    assert_eq!(
        visible
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["Test2", "Test10", "Test.txt"]
    );
    assert_eq!(candidates(Some(&items), Path::new(r"C:\"), true).len(), 4);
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
    let mut state = AddressSuggestions {
        parent: r"C:\".into(),
        pending: Some(rx),
        ..Default::default()
    };
    state.edit(&ctx, r"C:\á", r"D:\", source);
    state.edit(&ctx, r"C:\ár", r"D:\", source);
    tx.send(vec![
        Candidate::new("Árvore".into(), true),
        Candidate::new("Água".into(), true),
        Candidate::new("Outra Árvore".into(), true),
    ])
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
        .send(vec![Candidate::new("Another".into(), true)])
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
        listing: ListingKey {
            items_revision: Some(1),
            ..Default::default()
        },
        pending: Some(rx),
        ..Default::default()
    };
    tx.send(vec![Candidate::new("Test".into(), false)]).unwrap();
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
        Some(rx) => rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap(),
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
    std::fs::write(temp.path().join("file.txt"), b"").unwrap();
    let entries = candidates(None, temp.path(), false);
    assert_eq!(entries.len(), 2);
    assert!(entries[0].is_dir);
    assert_eq!(entries[0].name, "Folder");
    assert!(!entries[1].is_dir);
    assert_eq!(entries[1].name, "file.txt");
}
