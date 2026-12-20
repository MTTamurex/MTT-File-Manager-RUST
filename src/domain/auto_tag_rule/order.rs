use super::{matches_descendant, normalize_tag_path_key, ordered_rule_tags, AutoTagRule, FileTag};
use rustc_hash::FxHashMap;

fn has_ancestor(defs: &FxHashMap<i64, FileTag>, tag: i64, ancestor: i64) -> bool {
    // Bound the walk even if a malformed parent cycle reaches the UI.
    std::iter::successors(defs.get(&tag).and_then(|tag| tag.parent_id), |id| {
        defs.get(id)?.parent_id
    })
    .take(defs.len())
    .any(|id| id == ancestor)
}

/// Each ancestor must precede every assigned descendant, including children
/// on other branches. Keep the relative order of all tags outside the chain.
pub(crate) fn merge_rule_tags(
    assigned: &mut Vec<i64>,
    chain: &[i64],
    defs: &FxHashMap<i64, FileTag>,
) {
    let mut slot = 0;
    for (index, &id) in chain.iter().enumerate() {
        while slot < assigned.len()
            && !chain[index..].contains(&assigned[slot])
            && !has_ancestor(defs, assigned[slot], id)
        {
            slot += 1;
        }
        if slot == assigned.len() {
            assigned.extend_from_slice(&chain[index..]);
            return;
        }
        match assigned[slot..].iter().position(|&tag| tag == id) {
            Some(0) => {}
            Some(offset) if chain[index..].contains(&assigned[slot]) => {
                assigned.swap(slot, slot + offset);
            }
            // Pull the parent forward without swapping two other branches.
            Some(offset) => assigned[slot..=slot + offset].rotate_right(1),
            None => assigned.insert(slot, id),
        }
        slot += 1;
    }
}

struct RuleOrder {
    chain: Vec<i64>,
    folders: Vec<(String, bool)>,
}

/// Reuse the rule chains and normalized scopes across a snapshot or move batch.
pub(crate) struct AutoTagOrder<'a> {
    defs: &'a FxHashMap<i64, FileTag>,
    by_tag: FxHashMap<i64, RuleOrder>,
    applicable: Vec<i64>,
    present: Vec<i64>,
}

impl<'a> AutoTagOrder<'a> {
    pub(crate) fn new(rules: &[AutoTagRule], defs: &'a FxHashMap<i64, FileTag>) -> Self {
        let mut by_tag = FxHashMap::default();
        for rule in rules.iter().filter(|rule| rule.enabled) {
            let order = by_tag.entry(rule.tag_id).or_insert_with(|| RuleOrder {
                chain: ordered_rule_tags(defs, rule.tag_id),
                folders: Vec::new(),
            });
            order.folders.push((
                normalize_tag_path_key(&rule.folder_path),
                rule.include_subfolders,
            ));
        }
        Self {
            defs,
            by_tag,
            applicable: Vec::new(),
            present: Vec::new(),
        }
    }

    /// Moves and path aliases can split a chain across two sets of links.
    pub(crate) fn merge_existing(&mut self, key: &str, ids: &mut Vec<i64>, incoming: &[i64]) {
        for id in incoming {
            if !ids.contains(id) {
                ids.push(*id);
            }
        }
        self.restore(key, ids);
    }

    /// Reorder only links already present on a path with a matching rule.
    /// Collect targets up front because merging a chain moves IDs in place.
    pub(crate) fn restore(&mut self, key: &str, ids: &mut Vec<i64>) {
        if ids.len() < 2 || self.by_tag.is_empty() {
            return;
        }
        self.applicable.clear();
        self.applicable.extend(
            ids.iter()
                .copied()
                .filter(|id| self.by_tag.contains_key(id)),
        );
        for tag in &self.applicable {
            let order = &self.by_tag[tag];
            if order
                .folders
                .iter()
                .any(|(folder, recursive)| matches_descendant(key, folder, *recursive))
            {
                self.present.clear();
                self.present
                    .extend(order.chain.iter().copied().filter(|id| ids.contains(id)));
                merge_rule_tags(ids, &self.present, self.defs);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::file_tag::TagColor;
    use std::path::PathBuf;

    fn definitions(tags: &[(i64, Option<i64>)]) -> FxHashMap<i64, FileTag> {
        tags.iter()
            .map(|&(id, parent_id)| {
                let tag = FileTag {
                    id,
                    name: format!("Tag {id}"),
                    color: TagColor::Blue,
                    position: id,
                    parent_id,
                };
                (id, tag)
            })
            .collect()
    }

    fn rule(tag_id: i64) -> AutoTagRule {
        AutoTagRule {
            id: 1,
            folder_path: PathBuf::from(r"C:\Data"),
            tag_id,
            enabled: true,
            include_subfolders: false,
            position: 0,
        }
    }

    #[test]
    fn reapplying_a_rule_restores_parent_order_without_moving_unrelated_tags() {
        let defs = definitions(&[(1, Some(2)), (2, Some(3)), (3, None)]);
        let mut assigned = vec![9, 1, 8, 3, 2];
        merge_rule_tags(&mut assigned, &[3, 2, 1], &defs);
        assert_eq!(assigned, [9, 3, 8, 2, 1]);
        merge_rule_tags(&mut assigned, &[3, 2, 1], &defs);
        assert_eq!(assigned, [9, 3, 8, 2, 1]);
    }

    #[test]
    fn overlapping_rules_share_their_parents_in_either_order() {
        let defs = definitions(&[(1, Some(2)), (2, Some(3)), (3, None)]);
        let parent: &[i64] = &[3, 2];
        let child: &[i64] = &[3, 2, 1];
        for chains in [[parent, child], [child, parent]] {
            let mut assigned = Vec::new();
            for chain in chains {
                merge_rule_tags(&mut assigned, chain, &defs);
            }
            assert_eq!(assigned, [3, 2, 1]);
        }
    }

    #[test]
    fn adding_a_missing_root_keeps_the_parent_before_its_other_children() {
        let defs = definitions(&[(1, Some(2)), (2, Some(3)), (3, None)]);
        let mut assigned = vec![2, 1];
        merge_rule_tags(&mut assigned, &[3, 2], &defs);
        assert_eq!(assigned, [3, 2, 1]);
    }

    #[test]
    fn a_late_root_cannot_push_a_parent_behind_its_other_branch() {
        let defs = definitions(&[
            (3, None),
            (2, Some(3)),
            (1, Some(2)),
            (4, Some(2)),
            (5, Some(4)),
        ]);
        for mut assigned in [vec![2, 5, 9, 1, 3], vec![5, 9, 1]] {
            merge_rule_tags(&mut assigned, &[3, 2, 1], &defs);
            assert_eq!(assigned, [3, 2, 5, 9, 1]);
        }
    }

    #[test]
    fn reload_keeps_the_shared_parent_before_both_children() {
        for (root, parent) in [(3, 1), (1, 3)] {
            let defs = definitions(&[
                (root, None),
                (parent, Some(root)),
                (2, Some(parent)),
                (4, Some(parent)),
            ]);
            let mut ids = vec![1, 2, 3, 4];
            AutoTagOrder::new(&[rule(4)], &defs).restore(r"c:\data\file.txt", &mut ids);
            assert_eq!(ids, [root, parent, 2, 4]);
        }
    }

    #[test]
    fn reload_only_reorders_present_tags_within_enabled_rule_scopes() {
        let defs = definitions(&[(1, Some(3)), (3, Some(4)), (4, None)]);
        let rule = rule(1);
        let disabled = AutoTagRule {
            id: 2,
            enabled: false,
            include_subfolders: true,
            ..rule.clone()
        };
        let mut order = AutoTagOrder::new(&[rule, disabled], &defs);
        let mut ids = vec![1, 2, 3, 4];
        order.restore(r"c:\data\file.txt", &mut ids);
        assert_eq!(ids, [4, 2, 3, 1]);
        let mut partial = vec![1, 4];
        order.restore(r"c:\data\partial.txt", &mut partial);
        assert_eq!(partial, [4, 1]);
        let mut nested = vec![1, 3, 4];
        order.restore(r"c:\data\folder\file.txt", &mut nested);
        assert_eq!(nested, [1, 3, 4]);
    }
}
