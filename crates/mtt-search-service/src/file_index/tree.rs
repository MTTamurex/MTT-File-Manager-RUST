//! Walking the directory tree through primary names only.

use std::collections::HashSet;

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

    /// Like [`folder_tree_summary`](Self::folder_tree_summary), but the
    /// contents of `excluded` directories are not counted. An excluded
    /// directory still counts as a folder.
    pub fn folder_tree_summary_excluding(
        &self,
        dir_frn: u64,
        excluded: &HashSet<u64>,
    ) -> (u64, u64, u64, u64) {
        self.summarize_tree(dir_frn, |frn| excluded.contains(&frn))
    }
}
