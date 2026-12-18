use super::{FileMetrics, VolumeIndex};
use std::time::Instant;

#[cfg(test)]
mod tests;

impl VolumeIndex {
    /// A live repair measured only the logical size. Keep the allocation and
    /// don't overwrite a newer nonzero measurement from the journal.
    pub(crate) fn repair_zero_size(&mut self, frn: u64, size: u64, now: Instant) -> bool {
        let Some(record) = self.records.get(&frn) else {
            return false;
        };
        if size == 0 || record.size != 0 || record.is_dir() {
            return false;
        }
        let metrics = FileMetrics {
            logical_size: size,
            allocated_size: record.allocated_size,
        };
        self.update_file_metrics(frn, metrics, now)
    }

    /// Apply a measured value, including shrink/zero, to every indexed name.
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
        let old_size = record.size;
        let parent = record.parent_ref;
        (record.size, record.allocated_size) = (metrics.logical_size, metrics.allocated_size);
        self.apply_size_change(frn, parent, old_size, metrics.logical_size, now);
        self.binary_dirty = true;
        true
    }
}
