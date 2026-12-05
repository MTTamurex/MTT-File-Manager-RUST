//! Walking the directory tree through primary names only.

use super::{FileRecord, VolumeIndex};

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
