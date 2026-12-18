//! Walking the directory tree through primary names only.

use super::{FileRecord, VolumeIndex};
use crate::record_store::RecordStore;

/// The directory itself, then its primary parents. A missing record ends the
/// walk; the root FRN is yielded even when it has no record. Brent's cycle
/// detection needs no allocations or arbitrary cutoff for deep valid paths.
pub(crate) fn directory_chain(records: &RecordStore, start: u64) -> impl Iterator<Item = u64> + '_ {
    let mut current = start;
    let mut anchor = start;
    let mut span = 0usize;
    let mut window = 1usize;
    std::iter::once(start).chain(std::iter::from_fn(move || {
        if current == VolumeIndex::ROOT_FRN {
            return None;
        }
        let record = records.get(&current)?;
        if !record.is_dir() {
            return None;
        }
        current = VolumeIndex::primary_parent(current, record)?;
        if current == anchor {
            return None;
        }
        span += 1;
        if span == window {
            anchor = current;
            window = window.saturating_mul(2);
            span = 0;
        }
        Some(current)
    }))
}

impl VolumeIndex {
    /// Children whose primary name is in `dir_frn`. A hardlinked file is
    /// yielded once, under its primary parent.
    pub fn primary_children(&self, dir_frn: u64) -> impl Iterator<Item = (u64, &FileRecord)> {
        self.children
            .get(dir_frn)
            .unwrap_or_default()
            .iter()
            .filter_map(move |&child| {
                let record = self.records.get(&child)?;
                (child != dir_frn
                    && Self::normalized_parent_bucket(child, record.parent_ref) == dir_frn)
                    .then_some((child, record))
            })
    }

    /// Directory that lists `frn` under its primary name, the one
    /// [`Self::primary_children`] yields it from. `None` for the root.
    pub(crate) fn primary_parent(frn: u64, record: &FileRecord) -> Option<u64> {
        let parent = Self::normalized_parent_bucket(frn, record.parent_ref);
        (parent != frn).then_some(parent)
    }
}
