use crate::application::grouping::{is_grouping_rendered, GroupProjection};
use crate::domain::file_entry::{FileEntry, ViewMode};
use crate::domain::thumbnail::MAX_THUMBNAIL_SIDE;
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};

const MAX_UPLOAD_BYTES: usize = MAX_THUMBNAIL_SIDE as usize * MAX_THUMBNAIL_SIDE as usize * 4;

/// The next frame can make progress by uploading a queued item or admitting
/// another worker reply. A blocked queue otherwise waits for the scroll timer.
pub(super) fn needs_repaint(
    waiting_for_scroll: bool,
    has_more_incoming: bool,
    pending: usize,
    bytes: usize,
    max_items: usize,
    max_bytes: usize,
) -> bool {
    let can_receive = has_more_incoming && pending < max_items && bytes < max_bytes;
    can_receive || (pending > 0 && !waiting_for_scroll)
}

/// Reserve room for one full-size result only when no queued upload can run.
/// Normal trimming still protects the selection and visible paths in both panels.
pub(super) fn pending_limits<'a>(
    mut pending: impl ExactSizeIterator<Item = &'a Path>,
    bytes: usize,
    max_items: usize,
    max_bytes: usize,
    visible_only: Option<&FxHashSet<PathBuf>>,
) -> (usize, usize) {
    if (pending.len() >= max_items || bytes.saturating_add(MAX_UPLOAD_BYTES) > max_bytes)
        && visible_only.is_some_and(|visible| !pending.any(|path| visible.contains(path)))
    {
        return (
            max_items.saturating_sub(1),
            max_bytes.saturating_sub(MAX_UPLOAD_BYTES),
        );
    }
    (max_items, max_bytes)
}

#[derive(Default)]
pub(super) struct UploadOrder<'a> {
    ranks: FxHashMap<&'a Path, usize>,
}

impl<'a> UploadOrder<'a> {
    /// Add the active panel first so paths shown in both keep their first rank.
    pub(super) fn add_panel(
        &mut self,
        mode: ViewMode,
        projection: &GroupProjection,
        grouped: &'a [(usize, PathBuf)],
        items: &'a [FileEntry],
        range: Option<(usize, usize)>,
    ) {
        if is_grouping_rendered(mode, projection) {
            self.add_paths(grouped.iter().map(|(_, path)| path.as_path()));
        } else if let Some((first, last)) = range {
            let end = last.saturating_add(1).min(items.len());
            if let Some(visible) = items.get(first..end) {
                self.add_paths(visible.iter().map(|item| item.path.as_path()));
            }
        }
    }

    fn add_paths(&mut self, paths: impl ExactSizeIterator<Item = &'a Path>) {
        self.ranks.reserve(paths.len());
        for path in paths {
            let rank = self.ranks.len();
            self.ranks.entry(path).or_insert(rank);
        }
    }

    /// Prefer the eligible selection, then visual order, then queue order.
    pub(super) fn next_index<'q>(
        &self,
        paths: impl Iterator<Item = &'q Path>,
        selected: Option<&Path>,
        visible_only: Option<&FxHashSet<PathBuf>>,
    ) -> Option<usize> {
        let mut best = None;
        let mut best_rank = usize::MAX;
        for (index, path) in paths.enumerate() {
            if visible_only.is_some_and(|visible| !visible.contains(path)) {
                continue;
            }
            if selected == Some(path) {
                return Some(index);
            }
            let rank = self.ranks.get(path).copied().unwrap_or(usize::MAX);
            if selected.is_none() && (rank == 0 || self.ranks.is_empty()) {
                return Some(index);
            }
            if best.is_none() || rank < best_rank {
                best = Some(index);
                best_rank = rank;
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::grouping::{GroupKey, GroupSection};

    #[test]
    fn deferred_uploads_wake_only_when_another_result_can_enter() {
        let bytes = 2 * MAX_UPLOAD_BYTES;
        let wake = |incoming, pending, size| needs_repaint(true, incoming, pending, size, 4, bytes);
        assert!(!wake(false, 1, MAX_UPLOAD_BYTES));
        assert!(!wake(true, 4, MAX_UPLOAD_BYTES));
        assert!(!wake(true, 2, bytes));
        assert!(wake(true, 3, MAX_UPLOAD_BYTES));
        // An exhausted frame budget must not park eligible uploads.
        assert!(needs_repaint(false, false, 4, bytes, 4, bytes));
        assert!(needs_repaint(false, true, 0, 0, 4, bytes));
        assert!(!needs_repaint(false, false, 0, 0, 4, bytes));
    }

    #[test]
    fn blocked_queue_leaves_room_for_a_visible_result_by_count_and_bytes() {
        let paths = ["a.png", "b.png"].map(Path::new);
        let visible = FxHashSet::from_iter([PathBuf::from("c.png")]);
        let bytes = 2 * MAX_UPLOAD_BYTES;
        let limits = |queued, max_items, filter| {
            pending_limits(paths.into_iter(), queued, max_items, bytes, filter)
        };
        assert_eq!(limits(8, 2, Some(&visible)), (1, MAX_UPLOAD_BYTES));
        assert_eq!(limits(bytes, 4, Some(&visible)), (3, MAX_UPLOAD_BYTES));
        let (items, retained) = limits(bytes, 2, Some(&visible));
        assert!(needs_repaint(true, true, items, retained, 2, bytes));
        assert_eq!(
            limits(MAX_UPLOAD_BYTES + 4, 4, Some(&visible)),
            (3, MAX_UPLOAD_BYTES)
        );
        // No reservation when the queue can already drain or has space.
        assert_eq!(limits(MAX_UPLOAD_BYTES, 4, Some(&visible)), (4, bytes));
        assert_eq!(limits(bytes, 2, None), (2, bytes));
        let second_panel = FxHashSet::from_iter([paths[1].to_owned()]);
        assert_eq!(limits(bytes, 2, Some(&second_panel)), (2, bytes));
    }

    #[test]
    fn grouped_upload_ranks_preserve_visual_path_order_across_panels() {
        let projection = GroupProjection {
            sections: vec![GroupSection {
                key: GroupKey::LocalDrives,
                item_indices: [2, 0, 1].into(),
            }],
        };
        let first = [
            (2, "c.jpg".into()),
            (0, "a.jpg".into()),
            (1, "b.jpg".into()),
        ];
        let second = [(1, "b.jpg".into()), (0, "d.jpg".into())];
        let mut order = UploadOrder::default();
        order.add_panel(ViewMode::Grid, &projection, &first, &[], None);
        order.add_panel(ViewMode::List, &projection, &second, &[], None);
        for (rank, path) in ["c.jpg", "a.jpg", "b.jpg", "d.jpg"].iter().enumerate() {
            assert_eq!(order.ranks[Path::new(path)], rank);
        }
    }

    #[test]
    fn ordinary_ranges_are_inclusive_and_can_outlive_a_shortened_listing() {
        let items =
            ["a.jpg", "b.jpg", "c.jpg"].map(|path| FileEntry::from_path(path.into(), false));
        let mut order = UploadOrder::default();
        let projection = GroupProjection::default();
        for range in [None, Some((4, 5)), Some((2, 0)), Some((1, usize::MAX))] {
            order.add_panel(ViewMode::Grid, &projection, &[], &items, range);
        }
        assert_eq!(order.ranks.len(), 2);
        assert_eq!(order.ranks[items[1].path.as_path()], 0);
        assert_eq!(order.ranks[items[2].path.as_path()], 1);
    }

    #[test]
    fn offscreen_selection_cannot_starve_visible_work() {
        let paths = ["a.png", "b.png", "c.png"].map(Path::new);
        let visible = paths[1..].iter().map(|p| p.to_path_buf()).collect();
        let mut order = UploadOrder::default();
        order.add_paths(paths[1..].iter().rev().copied());
        let next = |selected, allowed| order.next_index(paths.into_iter(), selected, allowed);
        assert_eq!(next(Some(paths[0]), Some(&visible)), Some(2));
        assert_eq!(next(Some(paths[1]), Some(&visible)), Some(1));
        assert_eq!(next(Some(paths[0]), None), Some(0));
        assert_eq!(next(None, None), Some(2));
    }

    #[test]
    fn deferred_work_resumes_in_fifo_order_when_the_filter_is_removed() {
        let paths = ["a.png", "b.png"].map(Path::new);
        let visible = [PathBuf::from("c.png")].into_iter().collect();
        let order = UploadOrder::default();
        assert_eq!(
            order.next_index(paths.into_iter(), None, Some(&visible)),
            None
        );
        assert_eq!(order.next_index(paths.into_iter(), None, None), Some(0));
    }
}
