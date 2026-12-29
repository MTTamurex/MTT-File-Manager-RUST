//! Cached pixels and the subsequent source checks share one ordered channel.
//! Only an actual texture upload spends an upload slot.
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub conservative: bool,
    pub critical: bool,
    pub scrolling: bool,
    pub playing: bool,
    pub burst: bool,
    pub file_backlog: bool,
    pub spare_uploads: usize,
    pub spare_time: Duration,
}

impl Frame {
    fn limits(self) -> (usize, Duration) {
        let short = Duration::from_millis(2);
        let full = Duration::from_millis(8);
        if self.conservative {
            if self.critical || self.playing {
                return (1, short);
            }
            if self.scrolling {
                // Reuse idle file slots up to the normal scrolling limit.
                // Keep the short time budget and yield to outstanding file work.
                let limit = if self.burst || self.file_backlog || self.spare_time < short {
                    1
                } else {
                    self.spare_uploads.clamp(1, 3)
                };
                return (limit, short);
            }
            if self.burst || self.file_backlog {
                return (2, short);
            }
            // Borrow the unused file budget on a stationary grid. Keep the
            // previous two slots even if file work consumed the whole frame.
            return (
                self.spare_uploads.clamp(2, 12),
                self.spare_time.clamp(short, full),
            );
        }
        if self.critical {
            (if self.file_backlog { 2 } else { 6 }, short)
        } else if self.playing {
            (if self.file_backlog { 6 } else { 12 }, full)
        } else {
            (20, full)
        }
    }

    /// Returns (uploaded any textures, stopped at a limit). Even discarded
    /// results cost CPU time, so both the clock and a message cap apply.
    pub(super) fn drain(self, next: impl FnMut() -> Option<bool>) -> (bool, bool) {
        let start = Instant::now();
        self.drain_until(next, || start.elapsed())
    }

    fn drain_until(
        self,
        mut next: impl FnMut() -> Option<bool>,
        elapsed: impl Fn() -> Duration,
    ) -> (bool, bool) {
        let (limit, budget) = self.limits();
        let mut uploads = 0;
        for _ in 0..(limit * 8).min(48) {
            let Some(uploaded) = next() else {
                return (uploads > 0, false);
            };
            uploads += usize::from(uploaded);
            if uploads >= limit || elapsed() >= budget {
                break;
            }
        }
        (uploads > 0, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: Frame = Frame {
        conservative: true,
        critical: false,
        scrolling: false,
        playing: false,
        burst: false,
        file_backlog: false,
        spare_uploads: 12,
        spare_time: Duration::from_millis(6),
    };

    #[test]
    fn folder_preview_validations_do_not_spend_upload_slots() {
        let mut results = (0..48).flat_map(|_| [true, false]);
        let mut frames = 0;
        let mut images = 0;
        while images < 48 {
            let (uploaded, more) = IDLE.drain_until(
                || {
                    results
                        .next()
                        .inspect(|&image| images += usize::from(image))
                },
                || Duration::ZERO,
            );
            assert!(uploaded && more);
            frames += 1;
        }
        assert_eq!(frames, 4);
        assert_eq!(IDLE.drain(|| results.next()), (false, false));
    }

    #[test]
    fn folder_preview_drain_bounds_even_empty_completions() {
        let mut count = 0;
        let result = IDLE.drain_until(
            || {
                count += 1;
                Some(false)
            },
            || IDLE.spare_time,
        );
        assert_eq!((result, count), ((false, true), 1));
        let mut checks = std::iter::repeat_n(false, 100);
        assert_eq!(
            IDLE.drain_until(|| checks.next(), || Duration::ZERO),
            (false, true)
        );
        assert_eq!(checks.len(), 52);
    }

    #[test]
    fn folder_preview_scroll_uses_spare_file_slots_within_the_short_budget() {
        let scroll = Frame {
            scrolling: true,
            ..IDLE
        };
        let short = Duration::from_millis(2);
        for spare_uploads in 0..=6 {
            let frame = Frame {
                spare_uploads,
                ..scroll
            };
            assert_eq!(frame.limits(), (spare_uploads.clamp(1, 3), short));
        }
        for frame in [
            Frame {
                burst: true,
                ..scroll
            },
            Frame {
                file_backlog: true,
                ..scroll
            },
            Frame {
                playing: true,
                ..scroll
            },
            Frame {
                critical: true,
                ..scroll
            },
            Frame {
                spare_time: Duration::ZERO,
                ..scroll
            },
        ] {
            assert_eq!(frame.limits(), (1, short));
        }
    }

    #[test]
    fn folder_preview_only_borrows_spare_time_when_idle() {
        let short = Duration::from_millis(2);
        for frame in [
            Frame {
                playing: true,
                ..IDLE
            },
            Frame {
                critical: true,
                ..IDLE
            },
        ] {
            assert_eq!(frame.limits(), (1, short));
        }
        for frame in [
            Frame {
                burst: true,
                ..IDLE
            },
            Frame {
                file_backlog: true,
                ..IDLE
            },
            Frame {
                spare_uploads: 0,
                spare_time: Duration::ZERO,
                ..IDLE
            },
        ] {
            assert_eq!(frame.limits(), (2, short));
        }
        let mixed = Frame {
            spare_uploads: 5,
            spare_time: Duration::from_millis(3),
            ..IDLE
        };
        assert_eq!(mixed.limits(), (5, Duration::from_millis(3)));
    }
}
