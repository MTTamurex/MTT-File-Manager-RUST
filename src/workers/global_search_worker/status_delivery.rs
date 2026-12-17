//! Delivers service status to the UI only when the UI has a use for it.
//!
//! The worker polls the service while the UI tracks status (search overlay,
//! Indexing settings, indexing and folder-size notices). Each delivery wakes
//! the UI for a pass. A settled, unchanged status gives it nothing to show, so
//! it is not sent and the UI keeps sleeping. Progress phases are always
//! delivered: the notices that report them also act on elapsed time.

use std::sync::mpsc::Sender;

use mtt_search_protocol::VolumeStatus;

use super::GlobalSearchResponse;
use crate::infrastructure::user_session_search::SessionVolumeStatus;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct StatusSnapshot {
    pub available: bool,
    pub service_available: bool,
    pub total_indexed: u64,
    pub session_total_indexed: u64,
    pub indexing_in_progress: bool,
    pub volumes: Vec<VolumeStatus>,
    pub session_volumes: Vec<SessionVolumeStatus>,
}

impl StatusSnapshot {
    fn into_response(self) -> GlobalSearchResponse {
        GlobalSearchResponse::Status {
            available: self.available,
            service_available: self.service_available,
            total_indexed: self.total_indexed,
            session_total_indexed: self.session_total_indexed,
            indexing_in_progress: self.indexing_in_progress,
            volumes: self.volumes,
            session_volumes: self.session_volumes,
        }
    }
}

/// Sends `snapshot` when `always` is set or it differs from the last one
/// sent. Returns whether it was sent, i.e. whether the UI needs a pass.
pub(super) fn deliver(
    sender: &Sender<GlobalSearchResponse>,
    last_sent: &mut Option<StatusSnapshot>,
    always: bool,
    snapshot: StatusSnapshot,
) -> bool {
    if !always && last_sent.as_ref() == Some(&snapshot) {
        return false;
    }
    *last_sent = Some(snapshot.clone());
    let _ = sender.send(snapshot.into_response());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(total_indexed: u64) -> StatusSnapshot {
        StatusSnapshot {
            available: false,
            service_available: false,
            total_indexed,
            session_total_indexed: 0,
            indexing_in_progress: false,
            volumes: Vec::new(),
            session_volumes: Vec::new(),
        }
    }

    #[test]
    fn first_status_is_sent() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut last_sent = None;
        assert!(deliver(&sender, &mut last_sent, false, snapshot(1)));
        assert!(receiver.try_recv().is_ok());
    }

    #[test]
    fn unchanged_status_is_not_sent() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut last_sent = None;
        deliver(&sender, &mut last_sent, false, snapshot(1));
        let _ = receiver.try_recv();

        assert!(!deliver(&sender, &mut last_sent, false, snapshot(1)));
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn unchanged_status_is_sent_when_always_requested() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut last_sent = None;
        deliver(&sender, &mut last_sent, false, snapshot(1));
        let _ = receiver.try_recv();

        assert!(deliver(&sender, &mut last_sent, true, snapshot(1)));
        assert!(receiver.try_recv().is_ok());
    }

    #[test]
    fn changed_status_is_sent() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut last_sent = None;
        deliver(&sender, &mut last_sent, false, snapshot(1));
        let _ = receiver.try_recv();

        assert!(deliver(&sender, &mut last_sent, false, snapshot(2)));
        assert!(receiver.try_recv().is_ok());
    }
}
