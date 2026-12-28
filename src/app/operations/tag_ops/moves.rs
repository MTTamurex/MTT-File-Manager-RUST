//! Resolve a whole move batch against the pre-move snapshot, then publish once.
use super::persistence::TagWrite;
use super::*;
use crate::app::state::ImageViewerApp;
use crate::domain::auto_tag_rule::{AutoTagOrder, TagPathMoves};
use crate::domain::file_entry::FileEntry;
use std::sync::Arc;

#[derive(Default)]
struct TagMoves {
    changes: FxHashMap<PathBuf, Vec<i64>>,
    rows: Vec<(PathBuf, PathBuf, i64)>,
}

impl TagPathMoves {
    /// Copy rechecks wait for the persistence queue. The copied file or an
    /// enclosing folder can move again before that queue drains.
    fn remap_rechecks(&self, paths: &mut FxHashSet<PathBuf>) {
        if !paths.is_empty() {
            *paths = paths
                .drain()
                .map(|path| self.remap(&path).unwrap_or(path))
                .collect();
        }
    }

    fn plan_tags(
        &self,
        sources: &[PathBuf],
        index: &path_index::TagPathIndex,
        assignments: &FxHashMap<PathBuf, Vec<i64>>,
        order: &mut AutoTagOrder<'_>,
    ) -> TagMoves {
        let mut plan = TagMoves::default();
        let mut incoming: FxHashMap<_, Vec<_>> = FxHashMap::default();
        for source in sources {
            let Some(target) = self.remap(source) else {
                continue;
            };
            let target = index
                .canonical(&target)
                .filter(|existing| normalize_path_text(existing) != normalize_path_text(source))
                .unwrap_or(target);
            incoming
                .entry(target)
                .or_default()
                .push((source, &assignments[source]));
            // Clear all origins in the projection before resolving swaps.
            plan.changes.insert(source.clone(), Vec::new());
        }

        // Different spellings of one file can contribute separate parts of
        // the chain. Finish the union before emitting any rows for this path.
        for (target, links) in incoming {
            let assigned = plan
                .changes
                .entry(target.clone())
                .or_insert_with(|| assignments.get(&target).cloned().unwrap_or_default());
            let single_source = assigned.is_empty() && links.len() == 1;
            let key = normalize_path_text(&target);
            for &(_, ids) in &links {
                order.merge_existing(&key, assigned, ids);
            }
            for &id in assigned.iter() {
                for &(source, ids) in &links {
                    // Tags already applied at the destination by the watcher
                    // are visible, but only the source's rows can be moved.
                    if single_source || ids.contains(&id) {
                        plan.rows.push((source.clone(), target.clone(), id));
                    }
                }
            }
        }
        plan
    }

    fn remap_entry(&self, entry: &mut FileEntry) {
        if let Some(path) = self.remap(&entry.path) {
            entry.path = path;
            if let Some(name) = entry.path.file_name() {
                entry.name = name.to_string_lossy().into_owned();
            }
        }
        if let Some(cover) = &mut entry.folder_cover {
            if let Some(path) = self.remap(cover) {
                *cover = path;
            }
        }
    }

    fn remap_panel_rows(
        &self,
        already_renamed: bool,
        all: &mut Arc<Vec<FileEntry>>,
        visible: Option<&mut Arc<Vec<FileEntry>>>,
    ) {
        // A second, case-folded pass could rename a sibling in a folder
        // or a result from a different parent in a search.
        if already_renamed {
            return;
        }
        for rows in [Some(all), visible].into_iter().flatten() {
            for entry in Arc::make_mut(rows) {
                self.remap_entry(entry);
            }
        }
    }
}

impl ImageViewerApp {
    pub fn move_tag_assignments_for_path(&mut self, old: &Path, new: &Path) {
        self.move_tag_assignments_for_paths(&[(old.to_path_buf(), new.to_path_buf())]);
    }

    pub fn move_tag_assignments_for_paths(&mut self, pairs: &[(PathBuf, PathBuf)]) {
        self.move_tag_assignments_with_renamed_panels(pairs, false, false);
    }

    pub(in crate::app::operations) fn move_tag_assignments_with_renamed_panels(
        &mut self,
        pairs: &[(PathBuf, PathBuf)],
        active_renamed: bool,
        inactive_renamed: bool,
    ) {
        let pairs: Vec<_> = pairs
            .iter()
            .filter(|(old, new)| old != new)
            .cloned()
            .collect();
        let roots: Vec<_> = pairs.iter().map(|(old, _)| old.clone()).collect();
        let sources = self.tag_path_index.under_roots(&roots);
        if pairs.is_empty() || (sources.is_empty() && self.auto_tag_rules.is_empty()) {
            return;
        }
        let remapper = TagPathMoves::new(&pairs);
        remapper.remap_rechecks(&mut self.tag_updates.reapply_paths);
        // A watched folder can itself move. Resolve its new scope before
        // ordering the destination, even if it had no assignments yet.
        self.apply_rule_folder_remaps(remapper.rule_remaps(&self.auto_tag_rules));
        if sources.is_empty() {
            return;
        }
        let plan = remapper.plan_tags(
            &sources,
            &self.tag_path_index,
            &self.tag_assignments,
            &mut AutoTagOrder::new(&self.auto_tag_rules, &self.tag_definitions),
        );
        if !self.queue_tag_write(TagWrite::Move(plan.rows)) {
            return;
        }
        self.replace_tag_paths(plan.changes.into_iter().collect());
        let shared = Arc::ptr_eq(&self.items, &self.all_items);
        remapper.remap_panel_rows(
            active_renamed,
            &mut self.all_items,
            (!shared).then_some(&mut self.items),
        );
        if shared && !active_renamed {
            self.share_visible_items_from_all_items();
        }
        if let Some(panel) = self.dual_panel_inactive_state.as_mut() {
            remapper.remap_panel_rows(
                inactive_renamed,
                &mut panel.all_items,
                (!panel.items_snapshot_compact).then_some(&mut panel.items),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::auto_tag_rule::AutoTagRule;
    use crate::domain::file_tag::TagColor;

    fn check_renamed_panel(old: &Path, sibling: &Path) {
        let new = old.with_file_name("other.txt");
        let moves = TagPathMoves::new(&[(old.into(), new.clone())]);
        let mut all = Arc::new(vec![FileEntry {
            path: sibling.into(),
            name: sibling.file_name().unwrap().to_str().unwrap().into(),
            is_dir: false,
            size: 0,
            modified: 0,
            created: None,
            folder_cover: None,
            drive_info: None,
            sync_status: crate::domain::file_entry::SyncStatus::None,
            is_hidden: false,
            recycle_bin: None,
        }]);
        let mut visible = all.clone();
        let mut other_panel = all.clone();
        moves.remap_panel_rows(true, &mut all, Some(&mut visible));
        moves.remap_panel_rows(false, &mut other_panel, None);
        assert_eq!(other_panel[0].path, new);
        assert!(Arc::ptr_eq(&all, &visible));
        assert_eq!(all[0].path, sibling);
        moves.remap_panel_rows(false, &mut all, Some(&mut visible));
        assert_eq!(all[0].path, new);
        assert_eq!(visible[0].path, new);
        assert_eq!(visible[0].name, "other.txt");
    }

    #[test]
    fn handled_folder_and_search_rows_keep_their_siblings_across_tag_moves() {
        check_renamed_panel(Path::new(r"C:\Folder\a.txt"), Path::new(r"C:\Folder\A.txt"));
        check_renamed_panel(
            Path::new(r"C:\Folder\A\file.txt"),
            Path::new(r"C:\Folder\a\file.txt"),
        );
    }

    #[test]
    fn moving_tagged_items_orders_only_existing_links_in_the_rule_scope() {
        let defs = [(1, Some(2)), (2, Some(3)), (3, None), (4, None)]
            .into_iter()
            .map(|(id, parent_id)| {
                let tag = FileTag {
                    id,
                    parent_id,
                    name: format!("Tag {id}"),
                    color: TagColor::Blue,
                    position: id,
                };
                (id, tag)
            })
            .collect();
        let rule = AutoTagRule {
            id: 1,
            folder_path: PathBuf::from(r"D:\Target"),
            tag_id: 1,
            enabled: true,
            include_subfolders: true,
            position: 0,
        };
        let mut order = AutoTagOrder::new(&[rule], &defs);
        let source = PathBuf::from(r"C:\Data\file.txt");
        let mut check = |target: &str, ids: &[i64], existing: &[i64], expected: &[i64]| {
            let target = PathBuf::from(target);
            let mut assignments = FxHashMap::default();
            assignments.insert(source.clone(), ids.to_vec());
            if !existing.is_empty() {
                assignments.insert(target.clone(), existing.to_vec());
            }
            let index = path_index::TagPathIndex::build(&assignments);
            let plan = TagPathMoves::new(&[(source.clone(), target.clone())]).plan_tags(
                std::slice::from_ref(&source),
                &index,
                &assignments,
                &mut order,
            );
            assert!(plan.changes[&source].is_empty());
            assert_eq!(plan.changes[&target], expected);
            let moved: Vec<_> = plan.rows.iter().map(|row| row.2).collect();
            let expected_rows: Vec<_> = expected
                .iter()
                .copied()
                .filter(|id| ids.contains(id))
                .collect();
            assert_eq!(moved, expected_rows);
        };
        let target = r"d:\TARGET\Folder\file.txt";
        check(target, &[1, 2, 3], &[], &[3, 2, 1]);
        check(target, &[1, 3], &[4, 2], &[4, 3, 2, 1]);
        check(target, &[1, 3], &[], &[3, 1]);
        check(r"D:\Other\file.txt", &[1, 2, 3], &[], &[1, 2, 3]);
    }

    #[test]
    fn moving_split_aliases_writes_the_complete_chain_in_display_order() {
        let db = crate::infrastructure::app_state_db::AppStateDb::new_in_memory().unwrap();
        let child = db.create_tag("Child", TagColor::Blue, None).unwrap();
        let root = db.create_tag("Root", TagColor::Green, None).unwrap();
        let parent = db.create_tag("Parent", TagColor::Red, Some(root)).unwrap();
        assert!(db.update_tag_parent(child, Some(parent)));
        let defs = db.get_all_tags().into_iter().map(|t| (t.id, t)).collect();
        let rule = AutoTagRule {
            id: 1,
            folder_path: PathBuf::from(r"D:\Target"),
            tag_id: child,
            enabled: true,
            include_subfolders: true,
            position: 0,
        };
        let first = PathBuf::from(r"C:\Data\Árvore.txt");
        let second = PathBuf::from(r"C:\Data\árvore.txt");
        let target = rule.folder_path.join("file.txt");
        assert!(db.assign_tags_batch(std::slice::from_ref(&first), &[child]));
        assert!(db.assign_tags_batch(std::slice::from_ref(&second), &[parent, root]));
        let assignments = db.get_all_tag_assignments();
        let index = path_index::TagPathIndex::build(&assignments);
        let plan = TagPathMoves::new(&[(first.clone(), target.clone())]).plan_tags(
            &[first, second],
            &index,
            &assignments,
            &mut AutoTagOrder::new(&[rule], &defs),
        );
        assert_eq!(plan.changes[&target], [root, parent, child]);
        assert_eq!(db.move_tag_assignments_checked(&plan.rows), Some(true));
        assert_eq!(db.test_tag_insertion_order(&target), plan.changes[&target]);
    }

    #[test]
    fn pending_copy_checks_follow_moves_once_and_keep_unrelated_paths() {
        let folder = PathBuf::from(r"C:\Data");
        let target = PathBuf::from(r"D:\Target");
        let outside = PathBuf::from(r"C:\Data2\file.txt");
        let mut pending = [
            folder.join("file.txt"),
            target.join("file.txt"),
            outside.clone(),
        ]
        .into_iter()
        .collect();
        TagPathMoves::new(&[(folder, target.clone())]).remap_rechecks(&mut pending);
        assert_eq!(
            pending,
            [target.join("file.txt"), outside].into_iter().collect()
        );
    }

    #[test]
    fn nested_rule_moves_once_to_the_most_specific_destination_in_either_order() {
        let folder = PathBuf::from(r"C:\Data\Folder");
        let child = folder.join("Child");
        let target = PathBuf::from(r"D:\Target");
        let other = PathBuf::from(r"D:\Other");
        let rule = AutoTagRule {
            id: 1,
            folder_path: child.clone(),
            tag_id: 1,
            enabled: true,
            include_subfolders: true,
            position: 0,
        };
        let mut pairs = [(folder, target), (child.clone(), other.clone())];
        for _ in 0..2 {
            let moves = TagPathMoves::new(&pairs);
            assert_eq!(
                moves.rule_remaps(std::slice::from_ref(&rule)),
                [(rule.id, other.clone())]
            );
            assert_eq!(
                moves.remap(&child.join("file.txt")),
                Some(other.join("file.txt"))
            );
            pairs.reverse();
        }
    }

    #[test]
    fn batch_remapping_is_component_scoped_and_prefers_the_deepest_root() {
        let moves = TagPathMoves::new(&[
            (
                PathBuf::from(r"C:\Data\Folder"),
                PathBuf::from(r"D:\Target"),
            ),
            (
                PathBuf::from(r"C:\Data\Folder\Child"),
                PathBuf::from(r"D:\Other"),
            ),
        ]);
        assert_eq!(
            moves.remap(Path::new(r"\\?\C:\DATA\Folder\Child\file.txt")),
            Some(PathBuf::from(r"D:\Other\file.txt"))
        );
        assert!(moves
            .remap(Path::new(r"C:\Data\Folder-other\file.txt"))
            .is_none());
    }
}
