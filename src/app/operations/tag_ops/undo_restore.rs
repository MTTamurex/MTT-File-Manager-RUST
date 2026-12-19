//! Tags of deleted items, kept so undoing the delete can put them back.
use super::persistence::TagWrite;
use super::*;
use crate::app::state::ImageViewerApp;
use std::collections::BTreeMap;

impl ImageViewerApp {
    /// The tags of `roots` and of everything inside them.
    pub(crate) fn tag_assignments_under(&self, roots: &[PathBuf]) -> Vec<(PathBuf, Vec<i64>)> {
        self.tag_path_index
            .under_roots(roots)
            .into_iter()
            .filter_map(|path| {
                let ids = self.tag_assignments.get(&path)?.clone();
                (!ids.is_empty()).then_some((path, ids))
            })
            .collect()
    }

    /// Gives restored items back the tags they had. Tags deleted meanwhile
    /// stay deleted.
    pub(crate) fn restore_tag_assignments(&mut self, assignments: Vec<(PathBuf, Vec<i64>)>) {
        let assignments: Vec<(PathBuf, Vec<i64>)> = assignments
            .into_iter()
            .filter_map(|(path, ids)| {
                let ids: Vec<i64> = ids
                    .into_iter()
                    .filter(|id| self.tag_definitions.contains_key(id))
                    .collect();
                (!ids.is_empty()).then_some((path, ids))
            })
            .collect();
        // One write per distinct tag set: a write assigns the same tags to all its paths.
        let mut by_tags: BTreeMap<Vec<i64>, Vec<PathBuf>> = BTreeMap::new();
        for (path, ids) in &assignments {
            let mut ids = ids.clone();
            ids.sort_unstable();
            by_tags.entry(ids).or_default().push(path.clone());
        }
        let mut queued = true;
        for (ids, paths) in by_tags {
            queued &= self.queue_tag_write(TagWrite::Assign(paths, ids, Vec::new()));
        }
        if queued && !assignments.is_empty() {
            self.replace_tag_paths(assignments);
        }
    }
}
