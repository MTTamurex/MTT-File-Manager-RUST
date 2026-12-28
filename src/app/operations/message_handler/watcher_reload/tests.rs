use super::*;
use crate::app::dual_panel::ActivePanel::{Left, Right};
use crate::domain::special_paths::{
    search_view_path, tag_view_path, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID,
};

const A: &str = r"C:\Folder\A";
const B: &str = r"D:\Folder\B";
const TICK: Duration = Duration::from_millis(1);

#[test]
fn focus_changes_after_the_liveness_reply_while_its_folder_is_loading() {
    let start = Instant::now();
    for origin in [Left, Right] {
        let mut pending = [None, None];
        assert!(queue_reload(&mut pending, origin, 1, 10, A, start));
        let focused = origin.other();
        retain_visible(&mut pending, focused, 1, Some((B, 20)), Some((A, 10)));

        let due = start + DEBOUNCE + TICK;
        assert_eq!(
            take_due(&mut pending, focused, [false, true], due).0,
            [false; 2]
        );
        // A finishes while B is still loading. Only A may be refreshed.
        assert_eq!(
            take_due(&mut pending, focused, [true, false], due).0,
            [false, true]
        );
        assert_eq!(
            take_due(&mut pending, focused, [false; 2], due).0,
            [false; 2]
        );
    }
}

#[test]
fn create_and_rename_keep_the_first_deadline_and_rearm_the_other_panel() {
    let mut pending = [None, None];
    let start = Instant::now();
    let gap = DEBOUNCE / 2;
    assert!(queue_reload(&mut pending, Left, 1, 10, "D:", start));
    assert!(!queue_reload(
        &mut pending,
        Left,
        1,
        10,
        r"D:\",
        start + gap
    ));
    assert!(queue_reload(&mut pending, Right, 1, 20, A, start + gap));
    retain_visible(&mut pending, Right, 1, Some((A, 20)), Some(("d:/", 10)));

    let due = start + DEBOUNCE + TICK;
    assert_eq!(
        take_due(&mut pending, Right, [false; 2], due),
        ([false, true], Some(gap - TICK))
    );
    assert_eq!(
        take_due(&mut pending, Right, [false; 2], due + gap),
        ([true, false], None)
    );
}

#[test]
fn finished_no_refresh_keeps_the_request_through_cooldown_and_minimization() {
    let mut pending = [None, None];
    let start = Instant::now();
    assert!(queue_reload(&mut pending, Left, 1, 10, A, start));
    let mut cooldown = None;
    let finish = start + DEBOUNCE + TICK;
    assert!(!reload_allowed(&mut cooldown, finish, 1, false));

    // The operation finishes elsewhere, without starting a new load of A.
    let until = finish + Duration::from_secs(2);
    cooldown = Some(until);
    retain_visible(&mut pending, Right, 1, Some((B, 20)), Some((A, 10)));
    assert!(!reload_allowed(&mut cooldown, until - TICK, 0, false));
    assert_eq!(cooldown, Some(until));
    assert!(!reload_allowed(&mut cooldown, until, 0, true));
    assert!(reload_allowed(&mut cooldown, until, 0, false));
    assert_eq!(cooldown, None);
    assert_eq!(
        take_due(&mut pending, Right, [false; 2], until).0,
        [false, true]
    );
    assert!(pending.iter().all(Option::is_none));
}

#[test]
fn newer_scans_retire_only_their_own_request_even_for_the_same_folder() {
    let start = Instant::now();
    for (left, right, expected) in [
        (10, 20, [true, true]),
        (11, 20, [true, false]),
        (10, 21, [false, true]),
        (11, 21, [false, false]),
    ] {
        let mut pending = [None, None];
        assert!(queue_reload(&mut pending, Left, 1, 10, A, start));
        assert!(queue_reload(&mut pending, Right, 1, 20, A, start));
        retain_visible(&mut pending, Right, 1, Some((A, right)), Some((A, left)));
        let due = start + DEBOUNCE + TICK;
        assert_eq!(take_due(&mut pending, Right, [false; 2], due).0, expected);
        assert!(pending.iter().all(Option::is_none));
    }
}

#[test]
fn a_change_during_a_replacement_scan_gets_its_own_debounce() {
    let mut pending = [None, None];
    let start = Instant::now();
    let next = start + DEBOUNCE + TICK;
    assert!(queue_reload(&mut pending, Left, 1, 10, A, start));
    assert!(queue_reload(&mut pending, Left, 1, 11, A, next));
    assert_eq!(
        take_due(&mut pending, Left, [false; 2], next),
        ([false; 2], Some(DEBOUNCE))
    );
    assert_eq!(
        take_due(&mut pending, Left, [false; 2], next + DEBOUNCE + TICK).0,
        [true, false]
    );
}

#[test]
fn leaving_the_tab_or_folder_never_transfers_the_request_to_another_view() {
    let start = Instant::now();
    for (tab, inactive) in [
        (2, Some((A, 10))),
        (1, Some((A, 11))),
        (1, Some((B, 10))),
        (1, Some((r"C:\Folder\a", 10))),
        (1, None),
    ] {
        let mut pending = [None, None];
        assert!(queue_reload(&mut pending, Left, 1, 10, A, start));
        retain_visible(&mut pending, Right, tab, Some((A, 20)), inactive);
        assert!(pending.iter().all(Option::is_none));
    }
}

#[test]
fn deferred_reloads_keep_filesystem_filters_and_drive_relative_paths() {
    let mut pending = [None, None];
    let start = Instant::now();
    for view in [
        "",
        COMPUTER_VIEW_ID,
        RECYCLE_BIN_VIEW_ID,
        &tag_view_path(1),
        &search_view_path(2, A),
        r"\\server",
        r"C:\Folder\archive.zip\Folder",
    ] {
        assert!(!queue_reload(&mut pending, Left, 1, 10, view, start));
    }
    assert!(queue_reload(&mut pending, Left, 1, 10, "D:folder", start));
    assert!(queue_reload(
        &mut pending,
        Right,
        1,
        20,
        r"\\server\share\Folder",
        start
    ));
    retain_visible(
        &mut pending,
        Left,
        1,
        Some((r"D:\folder", 10)),
        Some((r"\\?\UNC\server\share\Folder", 20)),
    );
    assert_eq!(
        take_due(&mut pending, Left, [false; 2], start + DEBOUNCE + TICK).0,
        [false, true]
    );
}

#[cfg(feature = "notify-watcher")]
#[test]
fn overflow_absorbs_only_the_panels_it_recovers_after_a_focus_switch() {
    let start = Instant::now();
    let a = Some(Path::new(A));
    let b = Some(Path::new(B));
    for (lost, expected) in [
        ([a, None], [true, false]),
        ([b, None], [false, true]),
        ([a, b], [false, false]),
    ] {
        let mut pending = [None, None];
        assert!(queue_reload(&mut pending, Left, 1, 10, A, start));
        assert!(queue_reload(&mut pending, Right, 1, 20, B, start));
        let (current, inactive) = overflow_targets(lost, Path::new(B), a);
        absorb_overflow_reloads(&mut pending, Right, current, inactive.is_some());
        let due = start + DEBOUNCE + TICK;
        assert_eq!(take_due(&mut pending, Right, [false; 2], due).0, expected);
    }
}

#[cfg(feature = "notify-watcher")]
#[test]
fn recovery_waits_for_both_sources_of_retained_events() {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let mut deferred = std::collections::VecDeque::new();
    tx.send(crate::app::state::TimestampedNotifyEvent {
        received_at: Instant::now(),
        result: Ok(notify::Event::new(notify::EventKind::Any)),
        overflow: true,
    })
    .unwrap();
    assert!(replay_pending(&deferred, &rx));
    deferred.push_back(rx.try_recv().unwrap());
    assert!(replay_pending(&deferred, &rx));
    deferred.pop_front();
    assert!(!replay_pending(&deferred, &rx));
}

#[cfg(feature = "notify-watcher")]
#[test]
fn both_views_of_a_directory_follow_one_recovery_across_namespace_changes() {
    for (old, current, inactive) in [
        (r"\\?\C:\Data", "c:/Data/./", r"\??\C:\Data"),
        (
            r"\\?\UNC\server\share\Data",
            "//server/share/Data",
            r"\\server\share\Data",
        ),
        (r"D:\", "D:", "d:/"),
    ] {
        let pending = [Some(Path::new(old)), None];
        let current = Path::new(current);
        let inactive = Path::new(inactive);
        assert_eq!(
            overflow_targets(pending, current, Some(inactive)),
            (true, Some(inactive))
        );
        assert!(same_reload_folder(current, inactive));
    }
    assert!(!same_reload_folder(
        Path::new(r"\\?\C:\Data"),
        Path::new(r"C:\data")
    ));
}

#[cfg(feature = "notify-watcher")]
#[test]
fn overflow_follows_both_folders_across_focus_changes_only() {
    let left = Path::new(r"C:\Data\Left");
    let right = Path::new(r"D:\Right");
    let other = Path::new(r"C:\Data\left");
    let pending = [Some(left), Some(right)];
    assert_eq!(
        overflow_targets(pending, right, Some(Path::new("c:/Data/./Left/"))),
        (true, Some(left))
    );
    assert_eq!(
        overflow_targets(pending, other, Some(right)),
        (false, Some(right))
    );
    assert_eq!(overflow_targets(pending, left, Some(other)), (true, None));
    assert_eq!(overflow_targets(pending, other, None), (false, None));
    let tag = crate::domain::special_paths::tag_view_path(1);
    let tag = Path::new(&tag);
    let pending = [Some(tag), Some(left)];
    assert_eq!(
        overflow_targets(pending, tag, Some(left)),
        (false, Some(left))
    );
    assert_eq!(overflow_targets(pending, left, Some(tag)), (true, None));
}
