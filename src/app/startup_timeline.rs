//! Process-relative timestamps for the main-window startup timeline logs.

use super::init_workers::folder_load_pool::FolderLoadLane;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

static PROCESS_START: OnceLock<Instant> = OnceLock::new();

/// Records the startup origin. Only the first call has an effect.
pub fn start() {
    let _ = PROCESS_START.get_or_init(Instant::now);
}

/// Milliseconds since [`start`], or 0 when it was never called.
pub fn elapsed_ms() -> u128 {
    PROCESS_START
        .get()
        .map_or(0, |start| start.elapsed().as_millis())
}

pub(super) fn elapsed_ms_at(at: Instant) -> u128 {
    process_ms(PROCESS_START.get().copied(), at)
}

fn process_ms(start: Option<Instant>, at: Instant) -> u128 {
    start.map_or(0, |start| at.saturating_duration_since(start).as_millis())
}

// A shell activation can change focus after either physical pane has submitted.
// Keep only the latest attempt per lane until start_initial_folder consumes it.
#[derive(Default)]
pub(super) struct ListingSubmissions([Option<ListingAttempt>; 2]);

struct ListingAttempt {
    generation: usize,
    token: Arc<AtomicUsize>,
    accepted_at: Option<Instant>,
}

impl ListingSubmissions {
    pub(super) fn record(
        &mut self,
        lane: FolderLoadLane,
        generation: usize,
        token: &Arc<AtomicUsize>,
        accepted_at: Option<Instant>,
    ) {
        self.0[lane as usize] = Some(ListingAttempt {
            generation,
            token: Arc::clone(token),
            accepted_at,
        });
    }

    pub(super) fn result(
        &self,
        generation: usize,
        token: &Arc<AtomicUsize>,
        success: &'static str,
    ) -> (&'static str, Option<Instant>) {
        let attempt = self.0.iter().flatten().find(|attempt| {
            attempt.generation == generation
                && Arc::ptr_eq(&attempt.token, token)
                && token.load(Ordering::Relaxed) == generation
        });
        match attempt {
            Some(attempt) if attempt.accepted_at.is_some() => (success, attempt.accepted_at),
            Some(_) => ("rejected", None),
            None => ("skipped", None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FolderLoadLane::{LeftPanel, RightPanel};
    use super::*;
    use std::time::Duration;

    #[test]
    fn request_time_is_truncated_once_from_the_process_origin() {
        let origin = Instant::now();
        let sent = origin + Duration::from_micros(1_900);
        let observed = sent + Duration::from_micros(200);
        assert_eq!(process_ms(Some(origin), observed), 2);
        assert_eq!(process_ms(Some(origin), sent), 1);
        assert_eq!(process_ms(Some(observed), sent), 0);
        assert_eq!(process_ms(None, sent), 0);
    }

    #[test]
    fn earlier_shell_submission_survives_a_load_in_the_other_pane() {
        let mut listings = ListingSubmissions::default();
        let left = Arc::new(AtomicUsize::new(1));
        let right = Arc::new(AtomicUsize::new(2));
        let sent = Instant::now();
        listings.record(LeftPanel, 1, &left, Some(sent));
        listings.record(RightPanel, 2, &right, None);
        assert_eq!(
            listings.result(1, &left, "already_loading"),
            ("already_loading", Some(sent))
        );
        assert_eq!(listings.result(2, &right, "requested"), ("rejected", None));
    }

    #[test]
    fn a_rejection_replaces_the_previous_time_for_the_same_pane() {
        let mut listings = ListingSubmissions::default();
        let token = Arc::new(AtomicUsize::new(1));
        let sent = Instant::now();
        listings.record(LeftPanel, 1, &token, Some(sent));
        assert_eq!(
            listings.result(1, &token, "requested"),
            ("requested", Some(sent))
        );
        token.store(2, Ordering::Relaxed);
        listings.record(LeftPanel, 2, &token, None);
        assert_eq!(
            listings.result(2, &token, "already_loading"),
            ("rejected", None)
        );
    }

    #[test]
    fn detached_cancelled_and_unsubmitted_generations_have_no_request() {
        let mut listings = ListingSubmissions::default();
        let token = Arc::new(AtomicUsize::new(1));
        let detached = Arc::new(AtomicUsize::new(1));
        listings.record(RightPanel, 1, &token, Some(Instant::now()));
        assert_eq!(
            listings.result(1, &detached, "requested"),
            ("skipped", None)
        );
        token.store(2, Ordering::Relaxed);
        assert_eq!(listings.result(1, &token, "requested"), ("skipped", None));
        assert_eq!(listings.result(2, &token, "requested"), ("skipped", None));
    }
}
