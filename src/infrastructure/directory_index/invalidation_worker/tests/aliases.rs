use super::*;

#[test]
fn watcher_spellings_block_and_retire_persisted_namespace_paths() {
    for (stored, watched) in [
        (r"\\?\c:\Data\Folder", r"C:\Data\Folder"),
        (r"\??\C:\Data\Folder", "c:/Data/./Folder/"),
        (r"\\.\C:\Data\Folder", r"C:\Data\\Folder"),
        (r"\\?\UNC\server\share\Folder", r"\\server\share\Folder"),
    ] {
        let index = index();
        let wake = defer_worker(&index);
        let stored = Path::new(stored);
        let watched = Path::new(watched);
        let nested = stored.join("child");
        let sibling = stored.with_file_name("Folder2");
        for path in [stored, &nested, &sibling] {
            put(&index, path, 1).unwrap();
            assert_eq!(index.file_count_hint(path), Some(1));
        }
        assert!(index.invalidate_later(vec![(watched.to_owned(), true)]));
        assert_miss(&index, stored);
        assert_miss(&index, &nested);
        assert!(!index.requires_rescan(&sibling));
        wake.try_recv().unwrap().drain_invalidations();
        assert!(!index.requires_rescan(stored));
        assert_miss(&index, stored);
        assert_miss(&index, &nested);
        assert_eq!(index.get_directory(&sibling).unwrap().1[0].size, 1);
        assert_eq!(index.stats(), Some((1, 1)));
    }
}

#[test]
fn a_later_subtree_marker_survives_a_write_claiming_earlier_markers() {
    let index = index();
    let wake = defer_worker(&index);
    let root = Path::new(r"\\?\C:\Data");
    let child = Path::new(r"C:\Data\Folder");
    let sibling = Path::new(r"C:\Data\Other");
    put(&index, child, 1).unwrap();
    put(&index, sibling, 2).unwrap();
    assert!(index.invalidate_later(vec![(root.to_owned(), true), (child.to_owned(), false)]));
    let pending = &index.invalidations;
    let key = path_key::key("c:/Data/./Folder/");
    let write = pending.register_write(&key);
    let conn = index.conn.lock();
    let roots = pending.begin_write(&key, write).unwrap();
    assert_eq!(roots, [path_key::key(r"C:\Data")]);
    assert!(pending.blocks(&key));
    assert!(index.invalidate_later(vec![(PathBuf::from("c:/Data/"), true)]));
    pending.finish_write(&key, &roots);
    drop(conn);
    assert!(index.requires_rescan(sibling));
    assert_miss(&index, child);
    put(&index, child, 3).unwrap();
    wake.try_recv().unwrap().drain_invalidations();
    assert_eq!(index.get_directory(child).unwrap().1[0].size, 3);
    assert_miss(&index, sibling);
}

#[test]
fn unindexed_removals_need_no_writer_but_a_child_without_its_parent_does() {
    let index = index();
    let wake = defer_worker(&index);
    let root = PathBuf::from(r"C:\Data\Folder");
    let child = root.join("Child");
    put(&index, &child, 1).unwrap();
    index
        .conn
        .lock()
        .pragma_update(None, "query_only", true)
        .unwrap();
    let files: Vec<_> = (0..128)
        .map(|id| PathBuf::from(format!(r"C:\Data\file-{id}.txt")))
        .collect();
    let mut batch: Vec<_> = files.iter().map(|file| (file.clone(), true)).collect();
    batch.push((root.clone(), true));
    assert!(index.invalidate_later(batch));
    wake.try_recv().unwrap().drain_invalidations();
    assert!(files.iter().all(|file| !index.requires_rescan(file)));
    assert!(index.requires_rescan(&child));
    assert_miss(&index, &child);
    assert_eq!(index.stats(), Some((1, 1)));
    index
        .conn
        .lock()
        .pragma_update(None, "query_only", false)
        .unwrap();
    index.invalidate_recursive(&root).unwrap();
    assert!(!index.requires_rescan(&child));
    assert_eq!(index.stats(), Some((0, 0)));
}

#[test]
fn successful_parent_cleanup_retires_failed_children_only_within_its_range() {
    for replace in [false, true] {
        let index = index();
        let wake = defer_worker(&index);
        let root = Path::new(r"C:\Data\Folder");
        let child = root.join("old");
        let sibling = root.with_file_name("Folder2").join("old");
        for path in [&child, &sibling] {
            put(&index, path, 1).unwrap();
        }
        index
            .conn
            .lock()
            .pragma_update(None, "query_only", true)
            .unwrap();
        for path in [&child, &sibling] {
            assert!(index.invalidate_recursive(path).is_err());
            assert!(index.requires_rescan(path));
        }
        index
            .conn
            .lock()
            .pragma_update(None, "query_only", false)
            .unwrap();
        assert!(index.invalidate_later(vec![(PathBuf::from("c:/Data/./Folder/"), true)]));
        if replace {
            put(&index, &root.join("new"), 2).unwrap();
        }
        wake.try_recv().unwrap().drain_invalidations();
        assert!(!index.requires_rescan(&child));
        assert_miss(&index, &child);
        assert!(index.requires_rescan(&sibling));
        assert_miss(&index, &sibling);
    }
}
