//! Background thread-leak monitor.
//!
//! Counting this process's threads needs a system-wide `CreateToolhelp32Snapshot`
//! (40-150 ms), so it runs on a dedicated thread, never on the UI thread. Its
//! only output is a log warning, so the snapshot is taken only while logs are
//! captured (console attached or diagnostic mode on); otherwise the thread just
//! sleeps and an idle app does no periodic system-wide enumeration.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

static PEAK_THREAD_COUNT: AtomicU64 = AtomicU64::new(0);
static LAST_THREAD_WARN_TIMESTAMP: AtomicU64 = AtomicU64::new(0);
static LAST_THREAD_WARN_COUNT: AtomicU64 = AtomicU64::new(0);
static LAST_THREAD_CRITICAL_TIMESTAMP: AtomicU64 = AtomicU64::new(0);
static THREAD_CRITICAL_STREAK: AtomicU64 = AtomicU64::new(0);
/// Set by the UI thread so the monitor can suppress false thread-count
/// warnings during video playback.
static VIDEO_PREVIEW_ACTIVE: AtomicBool = AtomicBool::new(false);

/// 5 seconds is sufficient for leak detection.
const KERNEL_POLL_INTERVAL: Duration = Duration::from_secs(5);
/// Two samples belong to one streak when they are at most one poll interval
/// apart, plus slack for the snapshot itself and scheduling jitter.
const THREAD_CRITICAL_STREAK_GAP_MS: u64 = KERNEL_POLL_INTERVAL.as_millis() as u64 + 1_000;
/// Consecutive samples above the critical threshold before escalating
/// (about 30 s of sustained excess at the poll interval).
const THREAD_CRITICAL_STREAK_MIN: u64 = 6;
/// Minimum interval between repeated HIGH thread warnings for stable counts.
const THREAD_WARN_COOLDOWN_MS: u64 = 30_000;

/// Starts the monitor once and shares the current video-preview state.
pub(super) fn ensure_running(video_preview_active: bool) {
    VIDEO_PREVIEW_ACTIVE.store(video_preview_active, Ordering::Relaxed);
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        std::thread::Builder::new()
            .name("kernel-metrics".into())
            .spawn(poll_forever)
            .ok();
    });
}

fn poll_forever() {
    loop {
        std::thread::sleep(KERNEL_POLL_INTERVAL);
        if crate::infrastructure::diagnostic_logger::logs_are_captured() {
            sample();
        }
    }
}

fn sample() {
    let thread_count = crate::infrastructure::windows::count_current_process_threads();
    let prev_peak = PEAK_THREAD_COUNT.fetch_max(thread_count as u64, Ordering::Relaxed) as u32;
    let peak = prev_peak.max(thread_count);

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let cpu_count = std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(4);
    let expected_baseline =
        cpu_count * 2 + cpu_count.min(16) + cpu_count.min(8) + cpu_count.min(6) + 28;
    let warn_threshold = expected_baseline + 20;
    let critical_threshold = expected_baseline + 50;
    let stalled = crate::infrastructure::onedrive::get_stalled_io_workers();
    let video_active = VIDEO_PREVIEW_ACTIVE.load(Ordering::Relaxed);

    if thread_count >= critical_threshold {
        if is_video_preview_thread_spike_expected(video_active, stalled) {
            THREAD_CRITICAL_STREAK.store(0, Ordering::Relaxed);
        } else if should_emit_thread_critical(now, thread_count, critical_threshold, stalled) {
            log::error!(
                "[THREAD MONITOR] CRITICAL: {} threads (baseline: ~{}, peak: {}, stalled OneDrive I/O: {}). \
                 Possible sustained thread leak causing system-wide stalls.",
                thread_count,
                expected_baseline,
                peak,
                stalled
            );
            LAST_THREAD_WARN_TIMESTAMP.store(now, Ordering::Relaxed);
            LAST_THREAD_WARN_COUNT.store(thread_count as u64, Ordering::Relaxed);
        } else if should_emit_thread_warning(now, thread_count) {
            log::warn!(
                "[THREAD MONITOR] HIGH transient thread count: {} (baseline: ~{}, peak: {}, stalled OneDrive I/O: {})",
                thread_count,
                expected_baseline,
                peak,
                stalled
            );
        }
    } else if thread_count >= warn_threshold {
        THREAD_CRITICAL_STREAK.store(0, Ordering::Relaxed);
        if !is_video_preview_thread_spike_expected(video_active, stalled)
            && should_emit_thread_warning(now, thread_count)
        {
            log::warn!(
                "[THREAD MONITOR] HIGH thread count: {} (baseline: ~{}, peak: {}, stalled OneDrive I/O: {})",
                thread_count, expected_baseline, peak, stalled
            );
        }
    } else {
        THREAD_CRITICAL_STREAK.store(0, Ordering::Relaxed);
    }
}

/// Whether a sample taken at `now_ms` continues the streak of the previous
/// critical sample taken at `last_ms`.
fn continues_critical_streak(last_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(last_ms) <= THREAD_CRITICAL_STREAK_GAP_MS
}

fn should_emit_thread_critical(
    now_ms: u64,
    thread_count: u32,
    critical_threshold: u32,
    stalled_onedrive_workers: usize,
) -> bool {
    // If OneDrive workers are stalled, escalate immediately.
    if stalled_onedrive_workers > 0 {
        LAST_THREAD_CRITICAL_TIMESTAMP.store(now_ms, Ordering::Relaxed);
        THREAD_CRITICAL_STREAK.store(1, Ordering::Relaxed);
        return true;
    }

    // Very large overshoot is suspicious even if transient.
    if thread_count >= critical_threshold.saturating_add(25) {
        LAST_THREAD_CRITICAL_TIMESTAMP.store(now_ms, Ordering::Relaxed);
        THREAD_CRITICAL_STREAK.store(1, Ordering::Relaxed);
        return true;
    }

    let last_ts = LAST_THREAD_CRITICAL_TIMESTAMP.load(Ordering::Relaxed);
    let streak = if continues_critical_streak(last_ts, now_ms) {
        THREAD_CRITICAL_STREAK
            .load(Ordering::Relaxed)
            .saturating_add(1)
    } else {
        1
    };

    LAST_THREAD_CRITICAL_TIMESTAMP.store(now_ms, Ordering::Relaxed);
    THREAD_CRITICAL_STREAK.store(streak, Ordering::Relaxed);
    streak >= THREAD_CRITICAL_STREAK_MIN
}

fn should_emit_thread_warning(now_ms: u64, thread_count: u32) -> bool {
    let last_ts = LAST_THREAD_WARN_TIMESTAMP.load(Ordering::Relaxed);
    let last_count = LAST_THREAD_WARN_COUNT.load(Ordering::Relaxed) as u32;

    // Always emit when count grows meaningfully (>= +4 threads).
    if thread_count >= last_count.saturating_add(4) {
        LAST_THREAD_WARN_TIMESTAMP.store(now_ms, Ordering::Relaxed);
        LAST_THREAD_WARN_COUNT.store(thread_count as u64, Ordering::Relaxed);
        return true;
    }

    // For stable/slightly changing counts, rate-limit warning spam.
    if now_ms.saturating_sub(last_ts) >= THREAD_WARN_COOLDOWN_MS {
        LAST_THREAD_WARN_TIMESTAMP.store(now_ms, Ordering::Relaxed);
        LAST_THREAD_WARN_COUNT.store(thread_count as u64, Ordering::Relaxed);
        return true;
    }

    false
}

fn is_video_preview_thread_spike_expected(
    video_preview_active: bool,
    stalled_onedrive_workers: usize,
) -> bool {
    video_preview_active && stalled_onedrive_workers == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consecutive_polls_continue_a_critical_streak() {
        let poll = KERNEL_POLL_INTERVAL.as_millis() as u64;
        assert!(continues_critical_streak(10_000, 10_000 + poll));
        // Snapshot time and scheduling jitter must not break the streak.
        assert!(continues_critical_streak(10_000, 10_000 + poll + 150));
        // A skipped sample (logs not captured, or a long stall) restarts it.
        assert!(!continues_critical_streak(10_000, 10_000 + 2 * poll));
    }

    #[test]
    fn video_preview_spikes_are_expected_only_without_stalled_io() {
        assert!(is_video_preview_thread_spike_expected(true, 0));
        assert!(!is_video_preview_thread_spike_expected(true, 1));
        assert!(!is_video_preview_thread_spike_expected(false, 0));
    }
}
