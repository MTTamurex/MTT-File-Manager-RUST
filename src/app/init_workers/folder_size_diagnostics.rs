//! Numeric IPC timings, with no path data. Request IDs correlate starts and
//! finishes even if the OS or service delays a query for several seconds;
//! the kind of the last error is a fixed label, never the service's text.
use crate::app::folder_size_state::folder_trace_id;
use crate::infrastructure::diagnostic_logger::{
    self as diag, field_duration_ms, field_label, field_u64,
};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub(super) fn panel_started(path: &Path, id: u64, queued_at: Instant, preview: bool) {
    diag::diag_info(
        "folder_size_panel",
        "worker_started",
        &[
            field_u64("folder_id", folder_trace_id(path)),
            field_u64("panel_request_id", id),
            field_duration_ms("queue_wait", queued_at.elapsed()),
            diag::field_bool("index_preview", preview),
        ],
    );
}

pub(super) struct Query {
    started: Instant,
    id: u64,
    folder_id: u64,
    panel_request_id: u64,
    attempts: u64,
    outcome: &'static str,
    error_kind: &'static str,
    session: Option<u64>,
}

impl Query {
    pub(super) fn new(path: &Path, panel_request_id: u64) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let folder_id = folder_trace_id(path);
        diag::diag_info(
            "folder_size_query",
            "started",
            &[
                field_u64("folder_id", folder_id),
                field_u64("panel_request_id", panel_request_id),
                field_u64("request_id", id),
            ],
        );
        Self {
            started: Instant::now(),
            id,
            folder_id,
            panel_request_id,
            attempts: 0,
            outcome: "failed",
            error_kind: "none",
            session: diag::capture_session(),
        }
    }
    pub(super) fn attempt(&mut self) {
        self.attempts += 1;
    }
    pub(super) fn outcome(&mut self, outcome: &'static str) {
        self.outcome = outcome;
    }
    /// Label of the last error, kept when a later attempt succeeds.
    pub(super) fn error_kind(&mut self, kind: &'static str) {
        self.error_kind = kind;
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        if self.session.is_none() || self.session != diag::capture_session() {
            return;
        }
        diag::diag_info(
            "folder_size_query",
            "finished",
            &[
                field_u64("folder_id", self.folder_id),
                field_u64("panel_request_id", self.panel_request_id),
                field_u64("request_id", self.id),
                field_u64("attempts", self.attempts),
                field_duration_ms("duration", self.started.elapsed()),
                field_label("outcome", self.outcome),
                field_label("error_kind", self.error_kind),
            ],
        );
    }
}
