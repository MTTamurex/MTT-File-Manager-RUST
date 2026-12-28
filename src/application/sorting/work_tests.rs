use super::equivalence_tests::{row, sizes, MODES, POSITIONS};
use super::{sort, FoldersPosition, SortMode};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

// Per invocation, including comparisons made by Rayon workers.
#[derive(Debug, Default)]
pub(super) struct Work {
    comparisons: AtomicUsize,
    archive_checks: AtomicUsize,
    lookups: AtomicUsize,
    order_bytes: AtomicUsize,
}

impl Work {
    pub(super) fn comparison(&self) {
        self.comparisons.fetch_add(1, Relaxed);
    }

    pub(super) fn archive_check(&self) {
        self.archive_checks.fetch_add(1, Relaxed);
    }

    pub(super) fn lookup(&self) {
        self.lookups.fetch_add(1, Relaxed);
    }

    pub(super) fn record_order<K>(&self, order: &[(usize, K)]) {
        self.order_bytes
            .fetch_add(std::mem::size_of_val(order), Relaxed);
    }
}

fn measure(len: usize, mode: SortMode, position: FoldersPosition, with_map: bool) -> Work {
    let mut items: Vec<_> = (0..len).map(row).collect();
    let map = with_map.then(sizes);
    let work = Work::default();
    sort(&mut items, mode, false, position, map.as_ref(), &work);
    work
}

#[test]
fn properties_are_only_evaluated_when_needed() {
    // Each block of 14 rows contains 11 directory flags: six ordinary folders,
    // two archives, two drives and one recycled folder. Two sizes are pending.
    for mode in MODES {
        for position in POSITIONS {
            for with_map in [false, true] {
                let work = measure(14, mode, position, with_map);
                let mapped = with_map && mode == SortMode::Size;
                let checks = match position {
                    FoldersPosition::Mixed if mapped => 8,
                    FoldersPosition::Mixed => 0,
                    _ => 11,
                };
                assert_eq!(
                    work.archive_checks.load(Relaxed),
                    checks,
                    "{mode:?} {position:?}"
                );
                assert_eq!(work.lookups.load(Relaxed), if mapped { 6 } else { 0 });
            }
        }
    }
}

#[test]
fn grouping_archives_does_not_buffer_sizes_without_a_size_map() {
    let position = FoldersPosition::First;
    let mapped = measure(14, SortMode::Size, position, true);
    let grouped = measure(14, SortMode::Name, position, true);
    let metadata = measure(14, SortMode::Size, position, false);
    let bytes = grouped.order_bytes.load(Relaxed);
    assert!(bytes > 0 && bytes < mapped.order_bytes.load(Relaxed));
    assert_eq!(metadata.order_bytes.load(Relaxed), bytes);

    // The first three rows contain a file, a drive and an ordinary folder.
    let direct = measure(3, SortMode::Name, position, true);
    assert_eq!(direct.order_bytes.load(Relaxed), 0);
}

#[test]
fn parallel_work_is_bounded_by_rows_including_missing_and_duplicate_paths() {
    let blocks = 400;
    let work = measure(14 * blocks, SortMode::Size, FoldersPosition::First, true);
    assert_eq!(work.lookups.load(Relaxed), 6 * blocks);
    assert_eq!(work.archive_checks.load(Relaxed), 11 * blocks);
    assert!(work.comparisons.load(Relaxed) > 11 * blocks);
}

#[test]
fn empty_and_singleton_slices_do_no_work() {
    let map = sizes();
    let mut items = [row(2)];
    for len in [0, 1] {
        let work = Work::default();
        sort(
            &mut items[..len],
            SortMode::Size,
            false,
            FoldersPosition::First,
            Some(&map),
            &work,
        );
        assert_eq!(work.comparisons.load(Relaxed), 0);
        assert_eq!(work.archive_checks.load(Relaxed), 0);
        assert_eq!(work.lookups.load(Relaxed), 0);
    }
}

#[test]
#[ignore = "diagnostic: print per-sort comparison and property counts"]
fn report_work_by_mode() {
    for len in [5000, 5001] {
        for mode in MODES {
            for position in POSITIONS {
                for with_map in [false, true] {
                    let work = measure(len, mode, position, with_map);
                    eprintln!("{len} {mode:?} {position:?} map={with_map} {work:?}");
                }
            }
        }
    }
}
