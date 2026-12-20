use super::persistence::TagWrite;
use super::*;
use crate::app::state::ImageViewerApp;
use crate::domain::auto_tag_rule::{
    merge_rule_tags, ordered_rule_tags, remap_rule_folders, AutoTagOrder, AutoTagRule,
};
use crate::domain::file_tag::normalize_tag_path_text;
use std::path::Path;
use std::sync::Arc;

/// Use the same path identity as the worker's SQLite rows. The UI merges
/// Unicode aliases for display, but each alias must remain independently
/// addressable when moving or removing its assignments.
fn project_rule_assignments(
    paths: &[PathBuf],
    chain: &[i64],
    defs: &FxHashMap<i64, FileTag>,
    index: &path_index::TagPathIndex,
    assignments: &FxHashMap<PathBuf, Vec<i64>>,
) -> Vec<(PathBuf, Vec<i64>)> {
    let mut changes = FxHashMap::default();
    for path in paths {
        let Some(text) = path.to_str() else {
            continue;
        };
        let mut key = normalize_tag_path_text(text);
        key.make_ascii_lowercase();
        changes.entry(key).or_insert_with(|| {
            let stored = index.storage_alias(path).unwrap_or(path);
            let mut ids = assignments.get(stored).cloned().unwrap_or_default();
            merge_rule_tags(&mut ids, chain, defs);
            (stored.clone(), ids)
        });
    }
    changes.into_values().collect()
}

/// A rule or hierarchy edit can change display order without a filesystem
/// event. Only touch already assigned paths in this rule's folder.
fn refresh_rule_order(
    rule: &AutoTagRule,
    defs: &FxHashMap<i64, FileTag>,
    index: &path_index::TagPathIndex,
    assignments: &mut Arc<FxHashMap<PathBuf, Vec<i64>>>,
    normalized: &mut Arc<FxHashMap<String, Vec<i64>>>,
) -> bool {
    let mut changed = false;
    let mut order = AutoTagOrder::new(std::slice::from_ref(rule), defs);
    let mut sorted = Vec::new();
    for (key, paths) in index.descendants(&normalize_path_text(&rule.folder_path)) {
        let Some(ids) = normalized.get(key) else {
            continue;
        };
        if ids.len() < 2 || !ids.contains(&rule.tag_id) {
            continue;
        }
        let mut reordered = |ids: &Vec<i64>| {
            sorted.clone_from(ids);
            order.restore(key, &mut sorted);
            (sorted != *ids).then(|| std::mem::take(&mut sorted))
        };
        if let Some(next) = reordered(ids) {
            Arc::make_mut(normalized).insert(key.clone(), next);
            changed = true;
        } else if paths.len() == 1 {
            continue;
        }
        // Another alias can supply an early parent in the merged view even
        // while the separately stored child still precedes its own parent.
        for path in paths {
            if let Some(next) = assignments.get(path).and_then(&mut reordered) {
                Arc::make_mut(assignments).insert(path.clone(), next);
                changed = true;
            }
        }
    }
    changed
}

impl ImageViewerApp {
    /// Reloads rules from the database and pushes them to the worker. Called
    /// on startup and whenever a rule or tag hierarchy mutation can affect
    /// the worker's snapshot.
    pub fn reload_auto_tag_rules(&mut self) {
        let rules = self.app_state_db.get_auto_tag_rules();
        let previous = std::mem::replace(&mut self.auto_tag_rules, rules);
        self.refresh_auto_tag_order(|rule, _| !previous.contains(rule));
        self.auto_tag_status.retain(|id, _| {
            self.auto_tag_rules
                .iter()
                .any(|rule| rule.id == *id && rule.enabled)
        });
        self.sync_auto_tag_worker();
    }

    pub(super) fn refresh_auto_tag_order(
        &mut self,
        affected: impl Fn(&AutoTagRule, &FxHashMap<i64, FileTag>) -> bool,
    ) {
        for rule in &self.auto_tag_rules {
            if rule.enabled
                && self.tag_counts.contains_key(&rule.tag_id)
                && affected(rule, &self.tag_definitions)
                && refresh_rule_order(
                    rule,
                    &self.tag_definitions,
                    &self.tag_path_index,
                    &mut self.tag_assignments,
                    &mut self.tag_assignments_normalized,
                )
            {
                self.tag_updates.changed.insert(rule.tag_id);
                self.ui_ctx.request_repaint();
            }
        }
    }

    /// Sends the current rules and tag definitions to the worker thread.
    pub(crate) fn sync_auto_tag_worker(&self) {
        let defs = self.tag_definitions.values().cloned().collect();
        self.auto_tag_manager
            .send_rules_updated(self.auto_tag_rules.clone(), defs);
    }

    /// Mirrors worker-applied assignments into the in-memory state and heals
    /// any ancestry staleness in the database (the worker expands chains from
    /// its own, possibly outdated, definitions snapshot).
    pub fn apply_auto_tag_assignments(&mut self, assignments: &[(PathBuf, i64)]) {
        // Heal only while the actual rule tag is still assigned. Its parent
        // can remain assigned even after the user removes the child.
        let mut paths_by_tag: FxHashMap<i64, Vec<PathBuf>> = FxHashMap::default();
        for (path, rule_tag) in assignments {
            if !self.tag_definitions.contains_key(rule_tag) {
                continue; // tag deleted while the event was in flight
            }
            paths_by_tag
                .entry(*rule_tag)
                .or_default()
                .push(path.clone());
        }

        for (rule_tag, paths) in paths_by_tag {
            let chain = ordered_rule_tags(&self.tag_definitions, rule_tag);
            let changes = project_rule_assignments(
                &paths,
                &chain,
                &self.tag_definitions,
                &self.tag_path_index,
                &self.tag_assignments,
            );
            if self.queue_tag_write(TagWrite::HealAuto {
                paths,
                rule_tag,
                ids: chain,
            }) {
                self.replace_tag_paths(changes);
            }
        }
    }

    /// Re-applies matching rules to the given paths. Called after a copy's
    /// destination tags are cleared, so a rule tag applied by the watcher
    /// while the copy ran is not wiped by the clear.
    pub fn reapply_auto_tag_rules_for_paths(&mut self, paths: &[PathBuf]) {
        if self.auto_tag_rules.is_empty() || paths.is_empty() {
            return;
        }
        self.tag_updates.reapply_paths.extend(paths.iter().cloned());
        self.ui_ctx.request_repaint();
    }

    /// Follows folder renames/moves so watched folders keep working after the
    /// rename (DB + in-memory + worker snapshot).
    pub fn remap_auto_tag_rule_folders(&mut self, old_root: &Path, new_root: &Path) {
        let remaps = remap_rule_folders(&self.auto_tag_rules, old_root, new_root);
        self.apply_rule_folder_remaps(remaps);
    }

    pub(super) fn apply_rule_folder_remaps(&mut self, remaps: Vec<(i64, PathBuf)>) {
        let mut moved_folders = Vec::new();
        for (id, new_folder) in remaps {
            if self
                .app_state_db
                .rename_auto_tag_rule_folder(id, &new_folder)
            {
                if let Some(rule) = self.auto_tag_rules.iter_mut().find(|rule| rule.id == id) {
                    let old = std::mem::replace(&mut rule.folder_path, new_folder.clone());
                    moved_folders.push((old, new_folder));
                }
            }
        }
        if !moved_folders.is_empty() {
            self.auto_tag_manager.send_rules_with_moves(
                self.auto_tag_rules.clone(),
                self.tag_definitions.values().cloned().collect(),
                moved_folders,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::file_tag::TagColor;
    use crate::infrastructure::app_state_db::AppStateDb;

    #[test]
    fn changing_a_parent_refreshes_both_maps_without_adding_or_reapplying_tags() {
        let db = AppStateDb::new_in_memory().unwrap();
        let child = db.create_tag("Child", TagColor::Blue, None).unwrap();
        let root = db.create_tag("Root", TagColor::Green, None).unwrap();
        let parent = db.create_tag("Parent", TagColor::Red, Some(root)).unwrap();
        let mut defs: FxHashMap<_, _> = db.get_all_tags().into_iter().map(|t| (t.id, t)).collect();
        let rule = AutoTagRule {
            id: 1,
            folder_path: PathBuf::from(r"C:\Data"),
            tag_id: child,
            enabled: true,
            include_subfolders: false,
            position: 0,
        };
        let file = PathBuf::from(r"C:\Data\file.txt");
        let partial = PathBuf::from(r"C:\Data\partial.txt");
        let alias = PathBuf::from(r"C:\Data\Árvore.txt");
        let other = PathBuf::from(r"C:\Data\árvore.txt");
        let nested = PathBuf::from(r"C:\Data\Folder\file.txt");
        let outside = PathBuf::from(r"C:\Data2\file.txt");
        let mut snapshot = [
            (file.clone(), vec![child, root, parent]),
            (partial.clone(), vec![child, root]),
            (alias.clone(), vec![root, parent]),
            (other.clone(), vec![child, parent]),
            (nested.clone(), vec![child, root, parent]),
            (outside.clone(), vec![child, root, parent]),
        ]
        .into_iter()
        .collect();
        let index = path_index::TagPathIndex::build(&snapshot);
        let mut view = normalized::build_tag_assignments_normalized(
            &mut snapshot,
            std::slice::from_ref(&rule),
            &defs,
        );
        // The merged path already displays the parent from the first alias.
        view.insert(normalize_path_text(&alias), vec![root, parent, child]);
        let mut normalized = Arc::new(view);
        let mut raw = Arc::new(snapshot);
        let original = raw.clone();
        let original_view = normalized.clone();
        assert!(!refresh_rule_order(
            &rule,
            &defs,
            &index,
            &mut raw,
            &mut normalized
        ));
        assert!(Arc::ptr_eq(&original, &raw));
        assert!(Arc::ptr_eq(&original_view, &normalized));

        defs.get_mut(&child).unwrap().parent_id = Some(parent);
        assert!(refresh_rule_order(
            &rule,
            &defs,
            &index,
            &mut raw,
            &mut normalized
        ));
        assert_eq!(raw[&file], [root, parent, child]);
        assert_eq!(raw[&partial], [root, child]);
        assert_eq!(raw[&alias], [root, parent]);
        assert_eq!(raw[&other], [parent, child]);
        assert_eq!(
            normalized[&normalize_path_text(&alias)],
            [root, parent, child]
        );
        assert_eq!(raw[&nested], original[&nested]);
        assert_eq!(raw[&outside], original[&outside]);
        assert_eq!(
            original_view[&normalize_path_text(&file)],
            [child, root, parent]
        );
        for path in [&file, &partial, &nested, &outside] {
            assert_eq!(normalized[&normalize_path_text(path)], raw[path]);
        }
    }

    #[test]
    fn projected_paths_keep_the_storage_keys_needed_by_a_later_move() {
        let db = AppStateDb::new_in_memory().unwrap();
        let parent = db.create_tag("Parent", TagColor::Green, None).unwrap();
        let child = db
            .create_tag("Child", TagColor::Blue, Some(parent))
            .unwrap();
        let defs = db.get_all_tags().into_iter().map(|t| (t.id, t)).collect();
        let upper = PathBuf::from(r"C:\Data\Árvore.txt");
        let lower = PathBuf::from(r"C:\Data\árvore.txt");
        let alias = PathBuf::from(r"c:\DATA\áRVORE.TXT");
        let target = PathBuf::from(r"D:\Target\file.txt");
        assert!(db.assign_tags_batch(std::slice::from_ref(&upper), &[parent]));
        let mut snapshot = db.get_all_tag_assignments();
        let index = path_index::TagPathIndex::build(&snapshot);
        let paths = [lower.clone(), alias];
        let chain = ordered_rule_tags(&defs, child);
        assert!(db.assign_tags_batch(&paths, &chain));
        let changes = project_rule_assignments(&paths, &chain, &defs, &index, &snapshot);
        assert_eq!(changes, [(lower, vec![parent, child])]);
        snapshot.extend(changes);
        assert_eq!(snapshot, db.get_all_tag_assignments());

        let mut moves = Vec::new();
        for (path, ids) in snapshot {
            moves.extend(ids.into_iter().map(|id| (path.clone(), target.clone(), id)));
        }
        assert_eq!(db.move_tag_assignments_checked(&moves), Some(true));
        let moved = db.get_all_tag_assignments();
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[&target], [parent, child]);
    }
}
