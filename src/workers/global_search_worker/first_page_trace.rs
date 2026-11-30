use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

const TARGET: &str = "mtt_file_manager::global_search_timing";
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy)]
pub struct FirstPageTrace {
    id: u64,
    typed_at: Instant,
    dispatched_at: Instant,
}

impl FirstPageTrace {
    pub fn begin(typed_at: Instant, dispatched_at: Instant) -> Option<Self> {
        if !log::log_enabled!(target: TARGET, log::Level::Debug) {
            return None;
        }

        let trace = Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            typed_at,
            dispatched_at,
        };
        trace.stage("dispatched");
        Some(trace)
    }

    pub fn stage(self, stage: &str) {
        let now = Instant::now();
        log::debug!(
            target: TARGET,
            "pid={} id={} stage={} since_input_us={} since_dispatch_us={}",
            std::process::id(),
            self.id,
            stage,
            now.duration_since(self.typed_at).as_micros(),
            now.duration_since(self.dispatched_at).as_micros()
        );
    }

    pub fn matches_dispatch(self, active_dispatch: Option<Instant>) -> bool {
        active_dispatch == Some(self.dispatched_at)
    }
}
