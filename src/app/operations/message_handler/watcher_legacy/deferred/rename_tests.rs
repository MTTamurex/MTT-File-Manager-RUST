use super::*;
use notify::event::{Flag, ModifyKind, RenameMode};
use notify::{Event, EventKind};
use std::time::Instant;

fn rename(mode: RenameMode, paths: &[&str]) -> Event {
    let event = Event::new(EventKind::Modify(ModifyKind::Name(mode)));
    paths
        .iter()
        .fold(event, |event, path| event.add_path(PathBuf::from(*path)))
}

#[test]
fn paired_and_split_notifications_share_parents_including_before_an_early_exit() {
    let mut batch = RenameBatch::default();
    let mut changed = HashSet::new();
    for event in [
        rename(RenameMode::Both, &[r"D:\Source\a.txt", r"D:\Source\b.txt"]),
        rename(RenameMode::From, &[r"D:\Source\b.txt"]),
        rename(RenameMode::To, &[r"D:\Target\b.txt"]),
        rename(RenameMode::Both, &[r"D:\Target\b.txt", r"D:\Source\c.txt"]),
    ] {
        assert!(super::super::notify_event_is_name_change(&event));
        for path in &event.paths {
            batch.record_parent(path, &mut changed).unwrap();
        }
        assert!(batch.pending());
        assert_eq!(batch.early_targets, changed);
    }
    assert_eq!(
        changed,
        HashSet::from([PathBuf::from(r"D:\Source"), PathBuf::from(r"D:\Target")])
    );
    assert!(!batch.finish_redirect(&mut changed, &mut HashSet::new()));
}

#[test]
fn redirect_covers_only_changes_before_the_immediate_read() {
    for later_change in [false, true] {
        let mut batch = RenameBatch::default();
        let target = PathBuf::from(r"D:\New\Child");
        let mut changed = HashSet::from([target.clone()]);
        let mut metadata = HashSet::from([PathBuf::from(r"D:\Other")]);
        batch
            .record_parent(Path::new(r"D:\Old"), &mut changed)
            .unwrap();
        batch.redirected(&target, &mut changed, &mut metadata);
        assert!(!batch.pending());
        assert!(changed.is_empty() && metadata.is_empty());
        if later_change {
            batch
                .record_parent(Path::new("d:/new/./Child/file.txt"), &mut changed)
                .unwrap();
        }
        assert_eq!(batch.pending(), later_change);
        assert_eq!(
            batch.finish_redirect(&mut changed, &mut metadata),
            !later_change
        );
        assert!(changed.contains(&target));
        assert!(changed.contains(Path::new(r"D:\")));
        assert!(metadata.contains(Path::new(r"D:\Other")));
    }
}

#[test]
fn rescan_with_a_rename_preserves_both_parents_for_invalidation() {
    let event = TimestampedNotifyEvent {
        received_at: Instant::now(),
        result: Ok(rename(RenameMode::Both, &[r"D:\A\a.txt", r"D:\B\b.txt"]).set_flag(Flag::Rescan)),
        overflow: false,
    };
    assert!(reports_loss(&event));
    assert!(!marker_only(&event));
    let mut batch = RenameBatch::default();
    let mut changed = HashSet::new();
    for path in &event.result.unwrap().paths {
        batch.record_parent(path, &mut changed).unwrap();
    }
    assert_eq!(changed.len(), 2);
}
