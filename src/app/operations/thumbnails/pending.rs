use super::{ThumbnailData, ThumbnailPriority};
use crate::ui::cache::CacheManager;
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::path::PathBuf;

/// RAM and worker results share one queue entry per path. Use the marker
/// to avoid scanning the queue for every new result.
pub(in crate::app::operations) fn find<'a>(
    cache: &CacheManager,
    pending: &'a mut VecDeque<ThumbnailData>,
    path: &PathBuf,
) -> Option<&'a mut ThumbnailData> {
    if !cache.is_pending_upload(path) {
        return None;
    }
    pending.iter_mut().find(|item| item.path == *path)
}

/// A cloud sync notification may retry a file after its pixels reached the
/// upload queue. Raise their priority without decoding the same bucket again.
pub(super) fn reuse(
    queued: &mut ThumbnailData,
    epoch: u64,
    generation: usize,
    generations: [usize; 2],
    bucket: u32,
    priority: ThumbnailPriority,
) -> bool {
    let [active, inactive] = generations;
    if queued.request_epoch != epoch
        || (queued.generation != active && (inactive == 0 || queued.generation != inactive))
    {
        return false;
    }
    if generation == active {
        queued.generation = active;
    }
    queued.priority = queued.priority.min(priority);
    queued.requested_bucket >= bucket
}

/// Keep the queue position and the strongest priority for the same version.
/// Generations belong to panes, so their numeric order doesn't imply freshness.
pub(in crate::app::operations) fn merge(
    existing: &mut ThumbnailData,
    mut incoming: ThumbnailData,
    pending_bytes: usize,
    generations: [usize; 2],
) -> usize {
    let version = |data: &ThumbnailData| {
        let current = data.generation == generations[0]
            || (generations[1] != 0 && data.generation == generations[1]);
        (data.request_epoch, current)
    };
    match version(&incoming).cmp(&version(existing)) {
        Ordering::Less => return pending_bytes,
        Ordering::Equal => {
            // The active request must survive if the other pane navigates
            // away after supplying the larger image.
            if existing.generation == generations[0] || incoming.generation == generations[0] {
                existing.generation = generations[0];
                incoming.generation = generations[0];
            }
            existing.priority = existing.priority.min(incoming.priority);
            if (existing.width, existing.height) == (incoming.width, incoming.height) {
                // Both requests reached the same native size. Keep the proof
                // that a larger request produced no additional pixels.
                existing.requested_bucket =
                    existing.requested_bucket.max(incoming.requested_bucket);
                return pending_bytes;
            }
            if incoming.width.max(incoming.height) <= existing.width.max(existing.height) {
                return pending_bytes;
            }
            incoming.priority = existing.priority;
        }
        Ordering::Greater => {}
    }
    let bytes = pending_bytes
        .saturating_sub(existing.image_data.len())
        .saturating_add(incoming.image_data.len());
    *existing = incoming;
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::io_priority::IOPriority::{self, Interactive, Prefetch};

    fn result(width: u32, priority: IOPriority, epoch: u64) -> ThumbnailData {
        ThumbnailData {
            path: "image.png".into(),
            image_data: vec![0; width as usize * 4].into(),
            width,
            height: 1,
            requested_bucket: 128,
            generation: 1,
            request_epoch: epoch,
            priority,
            not_found: false,
            premultiplied: true,
        }
    }

    #[test]
    fn larger_prefetch_and_interactive_result_keep_quality_and_priority_in_either_order() {
        for (first, second) in [
            (result(2, Interactive, 1), result(4, Prefetch, 1)),
            (result(4, Prefetch, 1), result(2, Interactive, 1)),
        ] {
            let mut cache = CacheManager::new();
            cache.start_pending_upload(first.path.clone());
            let bytes = first.image_data.len() + 12;
            let mut queue = VecDeque::from([first]);
            let existing = find(&cache, &mut queue, &second.path).unwrap();
            assert_eq!(merge(existing, second, bytes, [1, 0]), 16 + 12);
            assert_eq!(existing.width, 4);
            assert_eq!(existing.priority, Interactive);
            assert!(cache.is_pending_upload(&existing.path));
            assert_eq!(queue.len(), 1);
        }
    }

    #[test]
    fn direct_retry_reuses_current_pixels_but_allows_a_real_upgrade() {
        let mut queued = result(16, Prefetch, 3);
        queued.generation = 2;
        assert!(!reuse(&mut queued, 4, 1, [1, 2], 128, Interactive));
        assert!(!reuse(&mut queued, 3, 1, [1, 0], 128, Interactive));
        assert_eq!((queued.priority, queued.generation), (Prefetch, 2));
        assert!(reuse(&mut queued, 3, 1, [1, 2], 128, Interactive));
        assert!(!reuse(&mut queued, 3, 2, [1, 2], 512, Prefetch));
        assert_eq!((queued.priority, queued.generation), (Interactive, 1));
        assert_eq!(queued.requested_bucket, 128);
    }

    #[test]
    fn identical_pixels_keep_the_largest_completed_bucket_only_for_the_same_revision() {
        let mut large = result(16, Prefetch, 1);
        large.requested_bucket = 512;
        let small = result(16, Interactive, 1);
        for (mut queued, next) in [(large.clone(), small.clone()), (small, large)] {
            assert_eq!(merge(&mut queued, next, 64, [1, 0]), 64);
            assert_eq!(queued.requested_bucket, 512);
            assert_eq!(queued.priority, Interactive);
            assert_eq!(merge(&mut queued, result(16, Prefetch, 2), 64, [1, 0]), 64);
            assert_eq!(queued.requested_bucket, 128);
        }
    }

    #[test]
    fn a_larger_stale_result_cannot_replace_new_pixels() {
        let mut queued = result(4, Interactive, 1);
        assert_eq!(merge(&mut queued, result(2, Interactive, 2), 16, [1, 0]), 8);
        assert_eq!(merge(&mut queued, result(4, Interactive, 1), 8, [1, 0]), 8);
        assert_eq!((queued.width, queued.request_epoch), (2, 2));
    }

    #[test]
    fn a_shared_upgrade_survives_navigation_only_for_a_current_request() {
        for active_first in [true, false] {
            let active = result(2, Interactive, 1);
            let mut other = result(4, Prefetch, 1);
            other.generation = 2;
            let (mut first, next) = if active_first {
                (active, other)
            } else {
                (other, active)
            };
            let bytes = first.image_data.len();
            assert_eq!(merge(&mut first, next, bytes, [1, 2]), 16);
            assert_eq!(
                (first.width, first.priority, first.generation),
                (4, Interactive, 1)
            );
        }

        for (old_generation, inactive) in [(3, 2), (0, 0)] {
            let mut retired = result(4, Prefetch, 1);
            retired.generation = old_generation;
            assert_eq!(
                merge(&mut retired, result(2, Interactive, 1), 16, [1, inactive]),
                8
            );
            assert_eq!((retired.width, retired.generation), (2, 1));
        }
    }
}
