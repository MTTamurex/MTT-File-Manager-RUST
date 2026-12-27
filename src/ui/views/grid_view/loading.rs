//! Loading markers and the worker queue are shared by both file panels.
use super::{prefetch::GroupedPrefetchCandidate, GridViewContext};
use crate::ui::cache::{FxHashSet, ThumbnailLoads};
use crate::workers::thumbnail::PriorityThumbnailQueue;
use std::ops::Range;
use std::path::PathBuf;

const LOADING_SET_CLEANUP_THRESHOLD: usize = 80;

pub(crate) fn needs_loading_cleanup(loading: usize) -> bool {
    loading > LOADING_SET_CLEANUP_THRESHOLD
}

pub(super) fn cleanup_rows(ctx: &mut GridViewContext, rows: Range<usize>, cols: usize) {
    if !needs_loading_cleanup(ctx.loading_set.len()) {
        return;
    }
    let margin = 8;
    let index = |row: usize| row.saturating_mul(cols).min(ctx.items.len());
    let first = index(rows.start.saturating_sub(margin));
    let end = index(rows.end.saturating_add(margin));
    let keep = ctx.items[first..end]
        .iter()
        .flat_map(|item| std::iter::once(&item.path).chain(item.folder_cover.iter()))
        .chain(ctx.selected_file.map(|item| &item.path))
        .collect();
    ctx.cancelled_thumbnail_loads = cleanup(
        ctx.loading_set,
        &keep,
        ctx.shared_visible_paths.as_ref(),
        ctx.thumbnail_queue,
    );
}

pub(super) fn cleanup_grouped(ctx: &mut GridViewContext, prefetch: &[GroupedPrefetchCandidate]) {
    let keep = ctx
        .visible_group_paths
        .iter()
        .map(|(_, path)| path)
        .chain(
            prefetch
                .iter()
                .filter_map(|candidate| ctx.items.get(candidate.item_index).map(|item| &item.path)),
        )
        .chain(ctx.selected_file.map(|item| &item.path))
        .collect();
    ctx.cancelled_thumbnail_loads = cleanup(
        ctx.loading_set,
        &keep,
        ctx.shared_visible_paths.as_ref(),
        ctx.thumbnail_queue,
    );
}

fn cleanup(
    loading: &mut ThumbnailLoads,
    local: &FxHashSet<&PathBuf>,
    shared: Option<&FxHashSet<PathBuf>>,
    queue: &PriorityThumbnailQueue,
) -> Vec<PathBuf> {
    let keep = |path: &PathBuf| local.contains(path) || shared.is_some_and(|s| s.contains(path));
    // Worker-owned requests must keep their loading markers.
    let cancelled =
        queue.cancel_offscreen_paths(loading.dispatched().filter(|(path, _)| !keep(path)));
    for path in &cancelled {
        loading.remove(path);
    }
    cancelled
}

#[test]
fn cancelling_a_scan_after_scrolling_cannot_strand_a_loading_marker() {
    use crate::workers::thumbnail::ThumbnailPriority;

    let path = PathBuf::from("image.jpg");
    let queue = PriorityThumbnailQueue::new();
    queue.push_bulk_scan(path.clone(), 1, 512, ThumbnailPriority::Prefetch, 0, 7);
    let mut loading = ThumbnailLoads::default();
    let id = loading.dispatch(&path);
    queue.push_for_view(
        path.clone(),
        1,
        128,
        ThumbnailPriority::Interactive,
        None,
        0,
        0,
        id,
    );
    let cancelled = cleanup(&mut loading, &FxHashSet::default(), None, &queue);
    assert_eq!(queue.pending_count(), 1);
    assert_eq!(queue.cancel_bulk_scan_session(7), 1);
    assert!(!loading.contains(&path));
    assert_eq!(cancelled, [path]);
}

#[test]
fn both_grid_layouts_protect_the_other_panel_and_its_worker_request() {
    use crate::workers::thumbnail::ThumbnailPriority;

    let visible = PathBuf::from("visible.jpg");
    let prefetch = PathBuf::from("prefetch.jpg");
    let shared = PathBuf::from("shared.jpg");
    let local = FxHashSet::from_iter([&visible, &prefetch]);
    let protected = FxHashSet::from_iter([shared.clone()]);
    let expected = FxHashSet::from_iter([visible.clone(), prefetch.clone(), shared.clone()]);
    let queue = PriorityThumbnailQueue::new();
    let mut loading = ThumbnailLoads::default();
    let claimed = PathBuf::from("in-flight.jpg");
    let mut enqueue = |path: &PathBuf| {
        let id = loading.dispatch(path);
        queue.push_for_view(
            path.clone(),
            1,
            128,
            ThumbnailPriority::Interactive,
            None,
            0,
            0,
            id,
        );
    };
    enqueue(&claimed);
    assert_eq!(queue.pop().unwrap().0, claimed);
    for path in &expected {
        enqueue(path);
    }
    for index in 0..=LOADING_SET_CLEANUP_THRESHOLD {
        enqueue(&format!("stale-{index}.jpg").into());
    }
    assert!(needs_loading_cleanup(loading.len()));
    let mut retained = expected.clone();
    retained.insert(claimed);
    let cancelled = cleanup(&mut loading, &local, Some(&protected), &queue);
    assert_eq!(cancelled.len(), LOADING_SET_CLEANUP_THRESHOLD + 1);
    assert_eq!(loading.len(), retained.len());
    assert!(retained.iter().all(|path| loading.contains(path)));
    assert!(cleanup(&mut loading, &local, Some(&protected), &queue).is_empty());
    assert_eq!(queue.pending_count(), expected.len());
    let cancelled = queue.cancel_normal_paths(std::slice::from_ref(&shared));
    assert_eq!(cancelled, vec![shared]);
}
