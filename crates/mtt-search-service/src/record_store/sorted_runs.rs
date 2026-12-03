//! Splits an ordered scan into independent runs, so they can be scanned in
//! parallel and their output concatenated in FRN order.

use super::{RecordStore, SortedRecordIter};

impl RecordStore {
    /// The live records after the exclusive FRN `after`, as consecutive runs
    /// of about `run_len` base records each. Concatenated, the runs yield
    /// exactly what [`RecordStore::iter_sorted_after`] yields.
    pub fn sorted_runs_after(
        &self,
        after: Option<u64>,
        run_len: usize,
    ) -> Vec<SortedRecordIter<'_>> {
        let whole = self.iter_sorted_after(after);
        let run_len = run_len.max(1);
        let (start, end) = (whole.base_index, whole.base_len);
        let overlay = whole.overlay;

        let mut runs = Vec::new();
        let mut from = start;
        let mut overlay_from = 0;
        loop {
            let to = (from + run_len).min(end);
            // Overlay records up to the run's last base FRN belong to it; the
            // last run also takes every overlay record after the base.
            let overlay_to = if to == end {
                overlay.len()
            } else {
                let upper = *self.base.frn_ref_at(to - 1);
                overlay_from + overlay[overlay_from..].partition_point(|(frn, _)| **frn <= upper)
            };
            runs.push(SortedRecordIter {
                store: self,
                base_index: from,
                base_len: to,
                overlay: overlay[overlay_from..overlay_to].to_vec(),
                overlay_index: 0,
            });
            if to == end {
                return runs;
            }
            from = to;
            overlay_from = overlay_to;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::file_index::FileRecord;
    use crate::record_store::RecordStore;

    fn record(size: u64) -> FileRecord {
        FileRecord {
            parent_ref: 5,
            size,
            allocated_size: size,
            name_offset: 0,
            name_len: 0,
            is_dir: 0,
            _pad: 0,
        }
    }

    #[test]
    fn runs_concatenate_to_the_ordered_scan_with_overlay_and_removals() {
        let mut store = RecordStore::new();
        for frn in (10..200).step_by(10) {
            store.insert(frn, record(frn));
        }
        store.compact();
        store.insert(15, record(15));
        store.insert(195, record(195));
        store.insert(500, record(500));
        store.remove(&40);

        for after in [None, Some(15), Some(100), Some(190), Some(1_000)] {
            let expected: Vec<u64> = store
                .iter_sorted_after(after)
                .map(|(&frn, _)| frn)
                .collect();
            for run_len in [1, 3, 7, 100] {
                let runs: Vec<u64> = store
                    .sorted_runs_after(after, run_len)
                    .into_iter()
                    .flatten()
                    .map(|(&frn, _)| frn)
                    .collect();
                assert_eq!(runs, expected, "after={after:?} run_len={run_len}");
            }
        }
    }
}
