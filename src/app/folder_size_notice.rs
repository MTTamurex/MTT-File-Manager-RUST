//! Tells the user folder sizes are being prepared after the service starts
//! (cache load, size refresh, per-user folder access), instead of leaving the
//! size column silently empty. Tracks once per app start.

use std::time::{Duration, Instant};

use mtt_search_protocol::VolumeStatus;

/// Short waits finish before a toast would be readable.
const SHOW_AFTER: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FolderSizeNoticeEvent {
    None,
    /// Show or update the toast; percent of folder access prepared, if known.
    Progress(Option<u8>),
    /// Folder sizes became available; `shown` says whether a toast is up.
    Ready {
        shown: bool,
    },
}

pub(crate) struct FolderSizeNotice {
    tracking: bool,
    busy_since: Option<Instant>,
    shown: Option<Option<u8>>,
}

impl FolderSizeNotice {
    pub(crate) fn new() -> Self {
        Self {
            tracking: true,
            busy_since: None,
            shown: None,
        }
    }

    pub(crate) fn is_tracking(&self) -> bool {
        self.tracking
    }

    /// Hand over to the initial-indexing notice. Returns whether a toast of
    /// this notice is up and must be removed.
    pub(crate) fn stop(&mut self) -> bool {
        self.tracking = false;
        self.shown.take().is_some()
    }

    pub(crate) fn observe_status(
        &mut self,
        available: bool,
        volumes: &[VolumeStatus],
        now: Instant,
    ) -> FolderSizeNoticeEvent {
        if !self.tracking || !available || volumes.is_empty() {
            return FolderSizeNoticeEvent::None;
        }
        // A full scan has its own initial-indexing notice.
        if volumes.iter().any(is_full_scan) {
            self.busy_since = None;
            return FolderSizeNoticeEvent::None;
        }
        // Volumes in error, rescanning without USN or not started do not
        // hold folder sizes back: their sizes are not served by the index.
        if !volumes.iter().any(is_preparing) {
            self.tracking = false;
            return FolderSizeNoticeEvent::Ready {
                shown: self.shown.is_some(),
            };
        }

        let since = *self.busy_since.get_or_insert(now);
        if now.duration_since(since) < SHOW_AFTER {
            return FolderSizeNoticeEvent::None;
        }
        let percent = access_percent(volumes);
        if self.shown.replace(percent) == Some(percent) {
            return FolderSizeNoticeEvent::None;
        }
        FolderSizeNoticeEvent::Progress(percent)
    }
}

fn is_full_scan(volume: &VolumeStatus) -> bool {
    volume.state == "scanning"
        && matches!(volume.phase.as_str(), "scanning_mft" | "filesystem_scan")
}

/// The index is loading or refreshing sizes, so folder sizes are not served
/// yet. File system walks of non-USN volumes are not included: their folder
/// sizes are computed by the app.
pub(crate) fn is_preparing(volume: &VolumeStatus) -> bool {
    let index_starting = volume.state == "scanning"
        && matches!(
            volume.phase.as_str(),
            "starting" | "loading_cache" | "catching_up" | "loading_sizes"
        );
    index_starting || volume.sizes_loading || volume.access_scope_progress.is_some()
}

pub(crate) fn access_percent(volumes: &[VolumeStatus]) -> Option<u8> {
    let (done, total) = volumes
        .iter()
        .filter_map(|volume| volume.access_scope_progress)
        .fold((0u64, 0u64), |(done, total), (d, t)| (done + d, total + t));
    (total > 0).then(|| (done.min(total) * 100 / total) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(state: &str, phase: &str, progress: Option<(u64, u64)>) -> VolumeStatus {
        VolumeStatus {
            drive_letter: 'C',
            state: state.to_string(),
            files_indexed: 10,
            phase: phase.to_string(),
            phase_progress: None,
            phase_total: None,
            sizes_loading: false,
            access_scope_progress: progress,
        }
    }

    #[test]
    fn ready_service_stops_tracking_without_a_toast() {
        let mut notice = FolderSizeNotice::new();
        let event = notice.observe_status(true, &[volume("ready", "ready", None)], Instant::now());
        assert_eq!(event, FolderSizeNoticeEvent::Ready { shown: false });
        assert!(!notice.is_tracking());
    }

    #[test]
    fn short_preparation_shows_nothing() {
        let mut notice = FolderSizeNotice::new();
        let start = Instant::now();
        let busy = [volume("ready", "ready", Some((1, 4)))];
        assert_eq!(
            notice.observe_status(true, &busy, start),
            FolderSizeNoticeEvent::None
        );
        assert_eq!(
            notice.observe_status(true, &[volume("ready", "ready", None)], start),
            FolderSizeNoticeEvent::Ready { shown: false }
        );
    }

    #[test]
    fn long_preparation_reports_progress_then_ready() {
        let mut notice = FolderSizeNotice::new();
        let start = Instant::now();
        let later = start + SHOW_AFTER;
        let loading = [volume("scanning", "loading_cache", None)];
        assert_eq!(
            notice.observe_status(true, &loading, start),
            FolderSizeNoticeEvent::None
        );
        assert_eq!(
            notice.observe_status(true, &loading, later),
            FolderSizeNoticeEvent::Progress(None)
        );
        assert_eq!(
            notice.observe_status(true, &loading, later),
            FolderSizeNoticeEvent::None
        );
        let access = [volume("ready", "ready", Some((1, 4)))];
        assert_eq!(
            notice.observe_status(true, &access, later),
            FolderSizeNoticeEvent::Progress(Some(25))
        );
        assert_eq!(
            notice.observe_status(true, &[volume("ready", "ready", None)], later),
            FolderSizeNoticeEvent::Ready { shown: true }
        );
    }

    #[test]
    fn other_volumes_do_not_keep_the_toast_open() {
        let mut notice = FolderSizeNotice::new();
        let start = Instant::now();
        let later = start + SHOW_AFTER;
        let mut busy = volume("ready", "ready", None);
        busy.sizes_loading = true;
        let removable = volume("scanning", "filesystem_refresh", None);
        let failed = volume("error", "error", None);
        notice.observe_status(true, &[busy.clone(), removable.clone()], start);
        assert_eq!(
            notice.observe_status(true, &[busy, removable.clone()], later),
            FolderSizeNoticeEvent::Progress(None)
        );
        assert_eq!(
            notice.observe_status(
                true,
                &[volume("ready", "ready", None), removable, failed],
                later
            ),
            FolderSizeNoticeEvent::Ready { shown: true }
        );
    }

    #[test]
    fn full_scan_is_left_to_the_initial_indexing_notice() {
        let mut notice = FolderSizeNotice::new();
        let start = Instant::now();
        let scan = [volume("scanning", "scanning_mft", None)];
        for at in [start, start + SHOW_AFTER * 5] {
            assert_eq!(
                notice.observe_status(true, &scan, at),
                FolderSizeNoticeEvent::None
            );
        }
        assert!(notice.is_tracking());
    }
}
