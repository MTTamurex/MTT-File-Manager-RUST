use super::{FileMetrics, VolumeIndex};
use std::time::Instant;

#[cfg(test)]
mod tests;

impl VolumeIndex {
    /// Apply a measured value, including shrink/zero, and invalidate ancestor
    /// folder caches only after the corrected value is visible in the index.
    pub(crate) fn update_file_metrics(
        &mut self,
        frn: u64,
        metrics: FileMetrics,
        now: Instant,
    ) -> bool {
        let Some(record) = self.records.get_mut(&frn) else {
            return false;
        };
        if record.is_dir()
            || (record.size, record.allocated_size)
                == (metrics.logical_size, metrics.allocated_size)
        {
            return false;
        }
        (record.size, record.allocated_size) = (metrics.logical_size, metrics.allocated_size);
        self.invalidate_totals(frn);
        let Some(record) = self.records.get(&frn) else {
            return true;
        };
        let parent = Self::normalized_parent_bucket(frn, record.parent_ref);
        self.binary_dirty = true;
        self.mark_modified(parent, now);
        true
    }
}
