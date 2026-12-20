use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::file_tag::{normalize_tag_path_key, normalize_tag_path_text, FileTag};
use super::tag_tree::ancestor_chain;

mod order;
pub(crate) use order::{merge_rule_tags, AutoTagOrder};

/// A folder-to-tag rule: items that appear inside `folder_path` automatically
/// receive `tag_id`. With `include_subfolders` the rule also covers anything
/// deeper; otherwise only direct children match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoTagRule {
    pub id: i64,
    pub folder_path: PathBuf,
    pub tag_id: i64,
    pub enabled: bool,
    pub include_subfolders: bool,
    pub position: i64,
}

/// Rules whose path scope covers `path`: the path may be the watched folder
/// itself, a direct child, or anything deeper (recursive rules only).
/// Case-insensitive, like every tag path key. Disabled rules never match;
/// Duplicate tags collapse, preferring recursive coverage when scopes overlap.
pub fn matching_rules<'a>(rules: &'a [AutoTagRule], path: &Path) -> Vec<&'a AutoTagRule> {
    matching_in_scope(rules, path, true)
}

/// A change to the watched folder can trigger a scan, but only its contents
/// receive the tag. Exclude roots before collapsing overlapping rules.
pub(crate) fn matching_item_rules<'a>(
    rules: &'a [AutoTagRule],
    path: &Path,
) -> Vec<&'a AutoTagRule> {
    matching_in_scope(rules, path, false)
}

fn matching_in_scope<'a>(
    rules: &'a [AutoTagRule],
    path: &Path,
    include_root: bool,
) -> Vec<&'a AutoTagRule> {
    let key = normalize_tag_path_key(path);
    let mut indices = FxHashMap::default();
    let mut matched: Vec<&AutoTagRule> = Vec::new();
    for rule in rules.iter().filter(|rule| rule.enabled) {
        let folder = normalize_tag_path_key(&rule.folder_path);
        if !(include_root && key == folder
            || matches_descendant(&key, &folder, rule.include_subfolders))
        {
            continue;
        }
        if let Some(&index) = indices.get(&rule.tag_id) {
            if rule.include_subfolders {
                matched[index] = rule;
            }
        } else {
            indices.insert(rule.tag_id, matched.len());
            matched.push(rule);
        }
    }
    matched
}

fn matches_descendant(item_key: &str, folder_key: &str, include_subfolders: bool) -> bool {
    let folder_key = folder_key.trim_end_matches('\\');
    let Some(suffix) = item_key
        .strip_prefix(folder_key)
        .and_then(|suffix| suffix.strip_prefix('\\'))
    else {
        return false;
    };
    !suffix.is_empty() && (include_subfolders || !suffix.contains('\\'))
}

/// Apply a rule from the root down to its target, regardless of tag creation order.
pub(crate) fn ordered_rule_tags(defs: &FxHashMap<i64, FileTag>, tag_id: i64) -> Vec<i64> {
    let mut chain = ancestor_chain(defs, tag_id);
    chain.reverse();
    chain
}

/// Only the links missing from `existing`, in application order.
pub fn chain_for_rule_tag(
    defs: &FxHashMap<i64, FileTag>,
    tag_id: i64,
    existing: &FxHashSet<i64>,
) -> Vec<i64> {
    let mut chain = ordered_rule_tags(defs, tag_id);
    chain.retain(|id| !existing.contains(id));
    chain
}

/// Match rules and assigned items against the same pre-move paths. Folding
/// case is only for matching: the watcher needs the actual destination name.
pub(crate) struct TagPathMoves(BTreeMap<PathBuf, PathBuf>);

impl TagPathMoves {
    pub(crate) fn new(pairs: &[(PathBuf, PathBuf)]) -> Self {
        Self(
            pairs
                .iter()
                .map(|(old, new)| (PathBuf::from(normalize_tag_path_key(old)), new.clone()))
                .collect(),
        )
    }

    pub(crate) fn remap(&self, path: &Path) -> Option<PathBuf> {
        let key = PathBuf::from(normalize_tag_path_key(path));
        for ancestor in key.ancestors() {
            if let Some(target) = self.0.get(ancestor) {
                if ancestor == key {
                    return Some(target.clone());
                }
                let original = PathBuf::from(normalize_tag_path_text(&path.to_string_lossy()));
                let suffix: PathBuf = original
                    .components()
                    .skip(ancestor.components().count())
                    .collect();
                return Some(target.join(suffix));
            }
        }
        None
    }

    pub(crate) fn rule_remaps(&self, rules: &[AutoTagRule]) -> Vec<(i64, PathBuf)> {
        rules
            .iter()
            .filter_map(|rule| Some((rule.id, self.remap(&rule.folder_path)?)))
            .collect()
    }
}

/// Folder rewrites needed when a watched folder (or one of its ancestors) is
/// renamed or moved: `(rule_id, new_folder_path)` for every affected rule.
pub fn remap_rule_folders(
    rules: &[AutoTagRule],
    old_root: &Path,
    new_root: &Path,
) -> Vec<(i64, PathBuf)> {
    TagPathMoves::new(&[(old_root.to_owned(), new_root.to_owned())]).rule_remaps(rules)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::file_tag::FileTag;
    use crate::domain::file_tag::TagColor;
    use rustc_hash::FxHashMap;

    fn rule(id: i64, folder: &str, tag_id: i64, enabled: bool) -> AutoTagRule {
        AutoTagRule {
            id,
            folder_path: PathBuf::from(folder),
            tag_id,
            enabled,
            include_subfolders: true,
            position: id,
        }
    }

    fn non_recursive_rule(id: i64, folder: &str, tag_id: i64) -> AutoTagRule {
        AutoTagRule {
            include_subfolders: false,
            ..rule(id, folder, tag_id, true)
        }
    }

    fn matched_tag_ids(rules: &[AutoTagRule], path: &Path) -> Vec<i64> {
        matching_rules(rules, path)
            .into_iter()
            .map(|rule| rule.tag_id)
            .collect()
    }

    #[test]
    fn matching_covers_folder_itself_children_and_depth() {
        let rules = vec![rule(1, r"C:\Media\Fotos", 7, true)];
        assert_eq!(
            matched_tag_ids(&rules, Path::new(r"C:\Media\Fotos")),
            vec![7]
        );
        assert_eq!(
            matched_tag_ids(&rules, Path::new(r"C:\Media\Fotos\trip.jpg")),
            vec![7]
        );
        assert_eq!(
            matched_tag_ids(&rules, Path::new(r"C:\Media\Fotos\2025\day\raw.png")),
            vec![7]
        );
        assert!(matched_tag_ids(&rules, Path::new(r"C:\Media\Músicas")).is_empty());
    }

    #[test]
    fn non_recursive_rules_match_only_direct_children() {
        let rules = vec![non_recursive_rule(1, r"C:\Media\Fotos", 7)];
        assert_eq!(
            matched_tag_ids(&rules, Path::new(r"C:\Media\Fotos\trip.jpg")),
            vec![7]
        );
        // A subfolder placed directly in the watched folder is a direct child
        // and matches the path scope; whether it gets tagged also depends on
        // the caller's file/folder check (subfolders are excluded when the
        // rule does not include them).
        assert_eq!(
            matched_tag_ids(&rules, Path::new(r"C:\Media\Fotos\2025")),
            vec![7]
        );
        assert!(matched_tag_ids(&rules, Path::new(r"C:\Media\Fotos\2025\raw.png")).is_empty());
    }

    #[test]
    fn sibling_prefixes_and_case_do_not_confuse_matching() {
        let rules = vec![rule(1, r"C:\Media\Fotos", 7, true)];
        assert!(matched_tag_ids(&rules, Path::new(r"C:\Media\Fotos2\x.jpg")).is_empty());
        assert_eq!(
            matched_tag_ids(&rules, Path::new(r"c:\MEDIA\FOTOS\a.jpg")),
            vec![7]
        );
    }

    #[test]
    fn disabled_rules_never_match_and_duplicates_collapse() {
        let rules = vec![
            rule(1, r"C:\Media", 7, false),
            rule(2, r"C:\Media", 7, true),
            rule(3, r"C:\Media", 8, true),
        ];
        assert_eq!(
            matched_tag_ids(&rules, Path::new(r"C:\Media\file.jpg")),
            vec![7, 8]
        );
    }

    #[test]
    fn unrelated_rule_does_not_hide_matching_rule_for_the_same_tag() {
        let rules = vec![
            rule(1, r"C:\Library\First", 7, true),
            rule(2, r"C:\Library\Second", 7, true),
        ];
        assert_eq!(
            matched_tag_ids(&rules, Path::new(r"C:\Library\Second\file.txt")),
            vec![7]
        );
    }

    #[test]
    fn recursive_scope_wins_when_the_same_tag_has_overlapping_rules() {
        let rules = [
            non_recursive_rule(1, r"C:\Library", 7),
            rule(2, r"C:\Library", 7, true),
        ];
        let matched = matching_rules(&rules, Path::new(r"C:\Library\Subfolder"));
        assert_eq!(matched.len(), 1);
        assert!(matched[0].include_subfolders);
    }

    #[test]
    fn a_nested_rule_root_can_still_be_tagged_by_the_outer_rule() {
        let outer = rule(1, r"C:\Data", 7, true);
        let inner = rule(2, r"C:\Data\Folder", 7, true);
        let path = inner.folder_path.clone();
        for rules in [[outer.clone(), inner.clone()], [inner, outer]] {
            let matched = matching_item_rules(&rules, &path);
            assert_eq!(matched.len(), 1);
            assert_eq!(matched[0].id, 1);
        }
    }

    #[test]
    fn drive_and_unc_roots_match_children_with_or_without_trailing_separator() {
        for root in [r"C:\", r"\\server\share\", r"\\server\share"] {
            let child = PathBuf::from(format!("{}\\file.txt", root.trim_end_matches('\\')));
            assert_eq!(matched_tag_ids(&[rule(1, root, 7, true)], &child), vec![7]);
            assert_eq!(
                matched_tag_ids(&[non_recursive_rule(1, root, 7)], &child),
                vec![7]
            );
            let nested =
                PathBuf::from(format!("{}\\folder\\file.txt", root.trim_end_matches('\\')));
            assert!(matched_tag_ids(&[non_recursive_rule(1, root, 7)], &nested).is_empty());
        }
    }

    #[test]
    fn chain_for_rule_tag_assigns_missing_parents_before_the_child() {
        let defs: FxHashMap<i64, FileTag> = [
            (
                1,
                FileTag {
                    id: 1,
                    name: "Fotos".into(),
                    color: TagColor::Blue,
                    position: 0,
                    parent_id: None,
                },
            ),
            (
                2,
                FileTag {
                    id: 2,
                    name: "Férias".into(),
                    color: TagColor::Blue,
                    position: 1,
                    parent_id: Some(1),
                },
            ),
        ]
        .into_iter()
        .collect();

        let empty = FxHashSet::default();
        assert_eq!(chain_for_rule_tag(&defs, 2, &empty), vec![1, 2]);

        let with_parent: FxHashSet<i64> = [1].into_iter().collect();
        assert_eq!(chain_for_rule_tag(&defs, 2, &with_parent), vec![2]);

        let with_child: FxHashSet<i64> = [2].into_iter().collect();
        assert_eq!(chain_for_rule_tag(&defs, 2, &with_child), vec![1]);
    }

    #[test]
    fn remap_follows_renamed_folder_and_its_subfolders() {
        let rules = vec![
            rule(1, r"C:\Media\Fotos", 7, true),
            rule(2, r"C:\Media\Fotos\2025", 8, true),
            rule(3, r"C:\Media\Músicas", 9, true),
        ];
        let remaps = remap_rule_folders(
            &rules,
            Path::new(r"C:\Media\Fotos"),
            Path::new(r"D:\Acervo"),
        );
        assert_eq!(
            remaps,
            vec![
                (1, PathBuf::from(r"D:\Acervo")),
                (2, PathBuf::from(r"D:\Acervo\2025")),
            ]
        );
    }

    #[test]
    fn remap_preserves_the_original_suffix_and_handles_drive_and_share_roots() {
        let target = Path::new(r"D:\Target\Árvore");
        for (old, folder) in [
            (r"C:\", r"C:\Data\Subfolder"),
            (r"\\server\share\", r"\\server\share\Data\Subfolder"),
            (r"C:\folder", r"\\?\C:\Folder\Data\Subfolder"),
        ] {
            let rules = [rule(1, folder, 7, true)];
            assert_eq!(
                remap_rule_folders(&rules, Path::new(old), target),
                [(1, target.join(r"Data\Subfolder"))]
            );
        }
    }
}
