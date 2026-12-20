//! Tags of deleted items, kept so undoing the delete can put them back.
use super::persistence::TagWrite;
use super::*;
use crate::app::state::ImageViewerApp;
use crate::domain::auto_tag_rule::{AutoTagOrder, AutoTagRule};
use std::collections::BTreeMap;

/// Group by the ordered IDs to write. Each path's display can also contain
/// tags the watcher applied while the file was being restored.
type RestoreBatches = BTreeMap<Vec<i64>, Vec<(PathBuf, Vec<i64>)>>;

fn restore_batches(
    saved: Vec<(PathBuf, Vec<i64>)>,
    current: &FxHashMap<PathBuf, Vec<i64>>,
    index: &path_index::TagPathIndex,
    rules: &[AutoTagRule],
    defs: &FxHashMap<i64, FileTag>,
) -> RestoreBatches {
    let mut order = AutoTagOrder::new(rules, defs);
    let mut batches = RestoreBatches::new();
    for (path, mut ids) in saved {
        ids.retain(|id| defs.contains_key(id));
        if ids.is_empty() {
            continue;
        }
        let path = index.storage_alias(&path).cloned().unwrap_or(path);
        let mut merged = current.get(&path).cloned().unwrap_or_default();
        order.merge_existing(&normalize_path_text(&path), &mut merged, &ids);
        // Never reinsert a watcher-only link from a potentially stale UI.
        let write_ids = merged
            .iter()
            .copied()
            .filter(|id| ids.contains(id))
            .collect();
        batches.entry(write_ids).or_default().push((path, merged));
    }
    batches
}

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
        let batches = restore_batches(
            assignments,
            &self.tag_assignments,
            &self.tag_path_index,
            &self.auto_tag_rules,
            &self.tag_definitions,
        );
        let mut changes = Vec::new();
        for (ids, batch) in batches {
            let paths = batch.iter().map(|(path, _)| path.clone()).collect();
            if self.queue_tag_write(TagWrite::Assign(paths, ids, Vec::new())) {
                changes.extend(batch);
            }
        }
        self.replace_tag_paths(changes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::file_tag::TagColor;
    use crate::infrastructure::app_state_db::AppStateDb;

    #[test]
    fn undo_writes_parents_first_and_preserves_a_concurrent_watcher_assignment() {
        let db = AppStateDb::new_in_memory().unwrap();
        let child = db.create_tag("Child", TagColor::Blue, None).unwrap();
        let root = db.create_tag("Root", TagColor::Red, None).unwrap();
        let parent = db
            .create_tag("Parent", TagColor::Green, Some(root))
            .unwrap();
        let extra = db.create_tag("Extra", TagColor::Blue, None).unwrap();
        assert!(db.update_tag_parent(child, Some(parent)));
        let defs = db.get_all_tags().into_iter().map(|t| (t.id, t)).collect();
        let rule = AutoTagRule {
            id: 1,
            folder_path: PathBuf::from(r"C:\Data"),
            tag_id: child,
            enabled: true,
            include_subfolders: true,
            position: 0,
        };
        let alias = PathBuf::from(r"c:\DATA\FILE.txt");
        let original = rule.folder_path.join("file.txt");
        let partial = rule.folder_path.join("partial.txt");
        let outside = PathBuf::from(r"D:\Other\file.txt");
        assert!(db.assign_tags_batch(std::slice::from_ref(&alias), &[extra]));
        let current = db.get_all_tag_assignments();
        let index = path_index::TagPathIndex::build(&current);
        let saved = vec![
            (original, vec![child, root, parent, -1]),
            (partial.clone(), vec![child, root]),
            (outside.clone(), vec![child, root, parent]),
        ];
        let batches = restore_batches(saved, &current, &index, &[rule], &defs);
        assert_eq!(batches.len(), 3);
        assert_eq!(
            batches[&vec![root, parent, child]],
            [(alias.clone(), vec![extra, root, parent, child])]
        );
        assert_eq!(batches[&vec![root, child]], [(partial, vec![root, child])]);
        assert_eq!(
            batches[&vec![child, root, parent]],
            [(outside, vec![child, root, parent])]
        );
        for (ids, batch) in batches {
            let paths: Vec<_> = batch.into_iter().map(|(path, _)| path).collect();
            assert!(db.assign_tags_batch(&paths, &ids));
        }
        assert_eq!(
            db.test_tag_insertion_order(&alias),
            [extra, root, parent, child]
        );
    }
}
