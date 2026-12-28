use super::super::{
    dual_panel_events::{folder_key_for_match, folder_path_for_load},
    panel_tab_cache::is_filesystem_panel_path,
};
use crate::app::state::{ImageViewerApp, TimestampedNotifyEvent};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};

#[cfg(test)]
mod rename_tests;

const MAX_DEFERRED_FS_EVENTS: usize = 2048;

#[derive(Default)]
pub(super) struct RenameBatch {
    // A missing-folder error can end the batch before its normal flush.
    early_targets: HashSet<PathBuf>,
    pub(super) invalidated_covers: HashSet<PathBuf>,
    redirect: Option<Redirect>,
}

#[derive(Default)]
struct Redirect {
    target: PathBuf,
    changed: HashSet<PathBuf>,
    metadata: HashSet<PathBuf>,
}

impl RenameBatch {
    pub(super) fn record_parent<'a>(
        &mut self,
        path: &'a Path,
        changed: &mut HashSet<PathBuf>,
    ) -> Option<&'a Path> {
        let parent = path.parent()?;
        if !self.early_targets.contains(parent) {
            self.early_targets.insert(parent.to_owned());
            if !changed.contains(parent) {
                changed.insert(parent.to_owned());
            }
        }
        Some(parent)
    }

    pub(super) fn pending(&self) -> bool {
        !self.early_targets.is_empty()
    }

    pub(super) fn before_navigation(
        mut self,
        app: &mut ImageViewerApp,
        extra: impl IntoIterator<Item = PathBuf>,
    ) {
        self.early_targets.extend(extra);
        if self.early_targets.is_empty() {
            return;
        }
        // The caller immediately redirects any pane under the vanished root.
        let current = Path::new(&app.navigation_state.current_path);
        if app.dual_panel_inactive_path().is_some_and(|view| {
            folder_key_for_match(Path::new(view)).starts_with(folder_key_for_match(current))
        }) {
            return;
        }
        let folders: Vec<_> = self.early_targets.iter().collect();
        app.reload_inactive_after_notify(&folders);
    }

    // An immediate navigation reads the new location. Only later events
    // can require a second scan, but keep all paths for cache invalidation.
    pub(super) fn redirected(
        &mut self,
        target: &Path,
        changed: &mut HashSet<PathBuf>,
        metadata: &mut HashSet<PathBuf>,
    ) {
        self.early_targets.clear();
        let read = self.redirect.get_or_insert_with(Redirect::default);
        read.target = folder_key_for_match(target);
        read.changed.extend(changed.drain());
        read.metadata.extend(metadata.drain());
    }

    pub(super) fn finish_redirect(
        self,
        changed: &mut HashSet<PathBuf>,
        metadata: &mut HashSet<PathBuf>,
    ) -> bool {
        let Some(read) = self.redirect else {
            return false;
        };
        let covered = !changed
            .iter()
            .chain(metadata.iter())
            .any(|folder| folder_key_for_match(folder) == read.target);
        changed.extend(read.changed);
        metadata.extend(read.metadata);
        covered
    }
}

pub(super) fn reports_loss(event: &TimestampedNotifyEvent) -> bool {
    event.overflow
        || match &event.result {
            Ok(event) => event.need_rescan(),
            Err(error) => matches!(&error.kind, notify::ErrorKind::Io(io)
                if io.raw_os_error() == Some(windows::Win32::Foundation::ERROR_NOTIFY_ENUM_DIR.0 as i32)),
        }
}

// A native rescan flag can accompany a real change. Only the synthetic
// channel marker, a pathless notification or a buffer error stands alone.
pub(super) fn marker_only(event: &TimestampedNotifyEvent) -> bool {
    event.overflow
        || !event
            .result
            .as_ref()
            .is_ok_and(|event| !event.paths.is_empty())
}

/// Report loss separately so all slots remain available to real notifications.
fn push(queue: &mut VecDeque<TimestampedNotifyEvent>, event: TimestampedNotifyEvent) -> bool {
    let lost = reports_loss(&event);
    if lost && marker_only(&event) {
        return true;
    }
    let full = queue.len() >= MAX_DEFERRED_FS_EVENTS;
    if full {
        queue.pop_front();
    }
    queue.push_back(event);
    full || lost
}

// A pathless "not found" from the old watch must not move the next folder
// up another level. Keep explicit changes, including those for the other pane.
fn retain_after_navigation(
    deferred: &mut VecDeque<TimestampedNotifyEvent>,
    incoming: &crossbeam_channel::Receiver<TimestampedNotifyEvent>,
) -> bool {
    let keep = |event: &TimestampedNotifyEvent| {
        event.overflow
            || !matches!(&event.result,
            Err(error) if error.paths.is_empty() && matches!(error.kind, notify::ErrorKind::PathNotFound))
    };
    deferred.retain(keep);
    let mut lost = false;
    for event in incoming.try_iter().take(incoming.len()).filter(keep) {
        lost |= push(deferred, event);
    }
    lost
}

fn arm_reload(
    pending: &mut Option<PathBuf>,
    pending_inactive: &mut Option<PathBuf>,
    current: &Path,
    inactive: Option<&Path>,
) -> bool {
    if (pending.as_deref() == Some(current) && pending_inactive.as_deref() == inactive)
        || (pending.as_deref() == inactive && pending_inactive.as_deref() == Some(current))
    {
        return false;
    }
    *pending = Some(current.to_owned());
    *pending_inactive = inactive.map(Path::to_owned);
    true
}

impl ImageViewerApp {
    pub(in crate::app::operations::message_handler) fn drain_pending_notify_events_after_folder_vanished(
        &mut self,
    ) {
        if retain_after_navigation(&mut self.deferred_fs_events, &self.fs_event_receiver) {
            self.schedule_watcher_overflow_reload();
        }
        if !self.deferred_fs_events.is_empty() {
            self.ui_ctx.request_repaint();
        }
    }

    pub(super) fn defer_watcher_events(&mut self, limit: usize) -> usize {
        let mut received = 0;
        let mut overflow = false;
        for mut event in self.fs_event_receiver.try_iter().take(limit) {
            received += 1;
            if !self.absorb_engine_remove_event(&mut event) {
                overflow |= push(&mut self.deferred_fs_events, event);
            }
        }
        if overflow {
            self.schedule_watcher_overflow_reload();
        }
        received
    }

    pub(in crate::app::operations::message_handler) fn schedule_watcher_overflow_reload(&mut self) {
        let current = PathBuf::from(&self.navigation_state.current_path);
        let inactive = self
            .dual_panel_inactive_state
            .as_ref()
            .filter(|_| self.dual_panel_enabled)
            .map(|panel| PathBuf::from(&panel.path));
        if !arm_reload(
            &mut self.watcher_overflow_reload_for,
            &mut self.watcher_overflow_reload_inactive_for,
            &current,
            inactive.as_deref(),
        ) {
            return;
        }
        for path in std::iter::once(&current).chain(inactive.as_ref().filter(|p| *p != &current)) {
            let Some(path) = path.to_str().filter(|s| is_filesystem_panel_path(s)) else {
                continue;
            };
            let path = folder_path_for_load(path);
            self.queue_folder_timestamp_refresh(
                &path,
                crate::app::folder_timestamp_state::RefreshReason::Watcher,
            );
            self.invalidate_directory_listing_caches(&path);
        }
        self.invalidate_all_inactive_panel_tab_snapshots();
    }

    pub(super) fn reload_inactive_after_notify(&mut self, folders: &[&PathBuf]) {
        // A deferred burst can span many frames. Its final full refresh
        // already covers each of these individual requests for the same pane.
        if self.live_overflow_targets().1.is_none() {
            self.reload_inactive_panel_if_matches(folders);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::CreateKind;
    use notify::{Event, EventKind};
    use std::time::Instant;

    fn change(id: usize) -> TimestampedNotifyEvent {
        TimestampedNotifyEvent {
            received_at: Instant::now(),
            result: Ok(Event::new(EventKind::Create(CreateKind::File))
                .add_path(PathBuf::from(format!("file-{id}.txt")))),
            overflow: false,
        }
    }

    #[test]
    fn a_full_queue_reports_the_first_loss_and_keeps_the_latest_real_events_in_order() {
        let mut queue = VecDeque::new();
        for id in 0..MAX_DEFERRED_FS_EVENTS {
            assert!(!push(&mut queue, change(id)));
        }
        for id in MAX_DEFERRED_FS_EVENTS..3 * MAX_DEFERRED_FS_EVENTS {
            assert!(push(&mut queue, change(id)));
            assert_eq!(queue.len(), MAX_DEFERRED_FS_EVENTS);
        }
        for (id, event) in (2 * MAX_DEFERRED_FS_EVENTS..).zip(queue) {
            assert!(!event.overflow);
            let result = event.result.unwrap();
            assert_eq!(result.kind, EventKind::Create(CreateKind::File));
            assert_eq!(result.paths, [PathBuf::from(format!("file-{id}.txt"))]);
        }
    }

    #[test]
    fn vanished_folder_keeps_changes_for_the_other_pane_and_recovers_a_lost_event() {
        let missing = || TimestampedNotifyEvent {
            received_at: Instant::now(),
            result: Err(notify::Error::path_not_found()),
            overflow: false,
        };
        let mut queue = VecDeque::from([missing(), change(1)]);
        let (tx, rx) = crossbeam_channel::bounded(4);
        tx.send(missing()).unwrap();
        tx.send(change(2)).unwrap();
        let mut marker = change(3);
        marker.overflow = true;
        tx.send(marker).unwrap();
        tx.send(change(4)).unwrap();
        assert!(retain_after_navigation(&mut queue, &rx));
        assert!(rx.is_empty());
        assert_eq!(queue.len(), 3);
        for (event, id) in queue.into_iter().zip([1, 2, 4]) {
            assert_eq!(
                event.result.unwrap().paths,
                [PathBuf::from(format!("file-{id}.txt"))]
            );
        }
    }

    #[test]
    fn channel_overflow_signals_reload_without_displacing_real_events() {
        let mut queue = VecDeque::new();
        assert!(!push(&mut queue, change(1)));
        let mut marker = change(2);
        marker.overflow = true;
        assert!(push(&mut queue, marker));
        assert!(!push(&mut queue, change(3)));
        assert_eq!(queue.len(), 2);
        assert!(queue.iter().all(|event| !event.overflow));
        assert_eq!(
            queue.pop_back().unwrap().result.unwrap().paths,
            [PathBuf::from("file-3.txt")]
        );
    }

    #[test]
    fn native_rescan_and_buffer_loss_reach_recovery_even_without_paths() {
        let mut queue = VecDeque::from([change(1)]);
        let mut event = change(2);
        event.result = Ok(Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan));
        assert!(reports_loss(&event));
        assert!(push(&mut queue, event));
        let mut event = change(3);
        event.result = Err(notify::Error::io(std::io::Error::from_raw_os_error(
            windows::Win32::Foundation::ERROR_NOTIFY_ENUM_DIR.0 as i32,
        )));
        assert!(reports_loss(&event));
        assert!(push(&mut queue, event));
        assert_eq!(queue.len(), 1);
        assert!(!reports_loss(&queue[0]));
    }

    #[test]
    fn a_rescan_attached_to_a_change_keeps_the_path_for_replay() {
        let mut queue = VecDeque::new();
        let mut event = change(7);
        event.result = event
            .result
            .map(|event| event.set_flag(notify::event::Flag::Rescan));
        assert!(push(&mut queue, event));
        let event = queue.pop_front().unwrap();
        assert!(reports_loss(&event));
        assert!(!marker_only(&event));
        assert_eq!(event.result.unwrap().paths, [PathBuf::from("file-7.txt")]);
    }

    #[test]
    fn losses_across_ticks_arm_one_reload_per_panel_until_consumed() {
        let left = Path::new(r"C:\Left");
        let right = Path::new(r"D:\Right");
        let mut active = None;
        let mut inactive = None;
        let mut queue = (0..MAX_DEFERRED_FS_EVENTS).map(change).collect();
        let mut requests = 0;
        for limit in [128, 50, 128, 50] {
            let mut lost = false;
            for id in 0..limit {
                lost |= push(&mut queue, change(id));
            }
            assert!(lost);
            if arm_reload(&mut active, &mut inactive, left, Some(right)) {
                requests += 1;
            }
        }
        assert_eq!(requests, 1);
        assert!(!arm_reload(&mut active, &mut inactive, right, Some(left)));
        assert_eq!(active.take().as_deref(), Some(left));
        assert_eq!(inactive.take().as_deref(), Some(right));
        assert!(arm_reload(&mut active, &mut inactive, left, Some(right)));
        assert!(arm_reload(&mut active, &mut inactive, right, None));
        assert_eq!(active.as_deref(), Some(right));
        assert!(inactive.is_none());
    }
}
