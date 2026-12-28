use super::*;

#[test]
fn late_merge_and_replace_count_but_only_keep_both_is_undoable() {
    for moving in [false, true] {
        let (temp, source, target) = folders();
        let paths = ["merged", "replaced.bin", "renamed.bin"].map(|name| source.join(name));
        fs::create_dir(&paths[0]).unwrap();
        for path in &paths[1..] {
            fs::write(path, b"source").unwrap();
        }
        let mut targets = probe(moving, &paths, &target);
        assert_eq!(targets.candidates.len(), 3);
        assert!(targets.occupied.is_empty());

        // All three names were taken by the time their Pre* callbacks ran.
        let merged = target.join("merged");
        let replaced = target.join("replaced.bin");
        let conflict = target.join("renamed.bin");
        fs::create_dir(&merged).unwrap();
        fs::write(merged.join("other.txt"), b"other").unwrap();
        fs::write(&replaced, b"other").unwrap();
        fs::write(&conflict, b"other").unwrap();
        targets
            .occupied
            .extend([&merged, &replaced, &conflict].map(|path| comparable_path(path)));

        let kept = target.join("renamed (2).bin");
        publish(moving, &paths[2], &kept);
        if moving {
            // Simulate consumed roots without overwriting the other entries.
            fs::rename(&source, temp.path().join("after")).unwrap();
        }
        let kept = fs::canonicalize(kept).unwrap();
        let outcome = tracked(vec![
            (paths[0].clone(), merged),
            (paths[1].clone(), replaced),
            (paths[2].clone(), kept.clone()),
        ]);
        assert!(super::super::super::copied_every_item(&outcome, &paths));
        let (tx, rx) = mpsc::channel();
        if moving {
            targets.finish_move_batch(
                HashSet::from([source]),
                target,
                paths.to_vec(),
                Some(7),
                outcome,
                &tx,
            );
            let FileOperationResult::UndoRecorded(UndoEntry::Move {
                items,
                left_behind: 2,
            }) = rx.try_recv().unwrap()
            else {
                panic!("Missing partial move undo")
            };
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].from, paths[2]);
            assert_eq!(items[0].to, kept);
            assert_eq!(items[0].identity, item_identity(&kept).unwrap());
            assert!(matches!(rx.try_recv().unwrap(),
                FileOperationResult::MoveBatchCompleted {
                    known_moved_pairs, moved_files, clipboard_paste_token: Some(7), ..
                } if known_moved_pairs.is_empty() && moved_files == paths
            ));
        } else {
            targets.finish_copy(paths.len(), target, outcome, &tx);
            let FileOperationResult::UndoRecorded(UndoEntry::Copy {
                items,
                left_behind: 2,
                ..
            }) = rx.try_recv().unwrap()
            else {
                panic!("Missing partial copy undo")
            };
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].path, kept);
            assert_eq!(items[0].identity, item_identity(&kept).unwrap());
            assert!(matches!(rx.try_recv().unwrap(),
                FileOperationResult::CopyCompleted { copied_dests, .. } if copied_dests.is_empty()
            ));
        }
        assert!(rx.try_recv().is_err());
    }
}
