use super::*;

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
    let (tx, rx) = mpsc::channel();
    let mut state = AddressSuggestions {
        parent: r"C:\".into(),
        pending: Some(rx),
        ..Default::default()
    };
    state.edit(&ctx, r"C:\á", r"D:\", None, false);
    state.edit(&ctx, r"C:\ár", r"D:\", None, false);
    tx.send(vec![
        Candidate::new("Árvore".into(), true),
        Candidate::new("Água".into(), true),
        Candidate::new("Outra Árvore".into(), true),
    ])
    .unwrap();
    assert!(state.poll(r"C:\ár"));
    assert_eq!(state.len(), 1);
    assert_eq!(state.get(0).name, "Árvore");
    state.edit(&ctx, r"C:\", r"D:\", None, false);
    assert_eq!(state.len(), 0);
    state.edit(&ctx, r"C:\Á", r"D:\", None, false);
    assert_eq!(state.len(), 2);
    assert!(state.pending.is_none());

    let (stale_tx, stale_rx) = mpsc::channel();
    state.pending = Some(stale_rx);
    state.edit(&ctx, r"D:\A", r"D:\", Some(&Arc::default()), false);
    assert!(stale_tx
        .send(vec![Candidate::new("Another".into(), true)])
        .is_err());
    assert_eq!(state.len(), 0);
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
