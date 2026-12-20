//! Case-insensitive, O(1)-lookup mirror of [`ImageViewerApp::tag_assignments`].
//!
//! `tag_assignments` keeps `PathBuf` keys (preserving original casing) so tag
//! mutations can detect and update an existing entry even when the filesystem
//! reports a different casing. Render code, however, runs `tag_ids_for_path`
//! once per visible item per frame; the previous `PathBuf::eq`-based fast path
//! silently fell back to an O(N) case-insensitive scan plus a `String`
//! allocation per comparison, which caused visible scroll lag in grid view when
//! many items had no tag (see `domain::file_tag::tag_ids_for_path`).
//!
//! To keep render O(1) without losing the casing tolerance needed for
//! mutations, we maintain `tag_assignments_normalized` — a parallel map keyed
//! by `normalize_tag_path_key(path)` (lowercased `\`-separated, no trailing
//! separator). Ordinary edits update touched keys incrementally; loading or
//! replacing a complete snapshot rebuilds the mirror and ordered path index.

use crate::app::state::ImageViewerApp;
use crate::domain::auto_tag_rule::{AutoTagOrder, AutoTagRule};
use crate::domain::file_tag::{normalize_tag_path_key, FileTag};
use rustc_hash::FxHashMap;
use std::collections::hash_map::Entry;
use std::path::PathBuf;
use std::sync::Arc;

/// Restore rule order and build the UI mirror using the same normalized keys.
pub(crate) fn build_tag_assignments_normalized(
    source: &mut FxHashMap<PathBuf, Vec<i64>>,
    rules: &[AutoTagRule],
    defs: &FxHashMap<i64, FileTag>,
) -> FxHashMap<String, Vec<i64>> {
    let mut order = AutoTagOrder::new(rules, defs);
    // A sibling can predate its parent even if the rule chain is sorted.
    let numeric_order_is_valid = defs
        .values()
        .all(|tag| tag.parent_id.is_none_or(|parent| parent < tag.id));
    let mut out: FxHashMap<String, Vec<i64>> =
        FxHashMap::with_capacity_and_hasher(source.len(), Default::default());
    for (path, ids) in source {
        let key = normalize_tag_path_key(path);
        if !numeric_order_is_valid || !ids.is_sorted() {
            order.restore(&key, ids);
        }
        match out.entry(key) {
            Entry::Occupied(mut occ) => {
                // SQLite NOCASE folds ASCII only. A Unicode alias can carry
                // the other half of this chain.
                let key = occ.key().clone();
                order.merge_existing(&key, occ.get_mut(), ids);
            }
            Entry::Vacant(vac) => {
                vac.insert(ids.clone());
            }
        }
    }
    out
}

impl ImageViewerApp {
    /// Replaces `tag_assignments` and rebuilds the normalized mirror in one
    /// step. Prefer this over assigning `tag_assignments` directly so the two
    /// maps cannot drift.
    pub(crate) fn set_tag_assignments(&mut self, mut new: FxHashMap<PathBuf, Vec<i64>>) {
        let normalized =
            build_tag_assignments_normalized(&mut new, &self.auto_tag_rules, &self.tag_definitions);
        self.tag_path_index = super::path_index::TagPathIndex::build(&new);
        self.tag_assignments = Arc::new(new);
        self.tag_assignments_normalized = Arc::new(normalized);
        self.mark_tag_assignments_changed();
    }

    /// Rebuild after whole-map changes (for example, deleting a tag definition).
    /// Normal path edits use `replace_tag_paths` to avoid a global rebuild.
    pub(crate) fn sync_tag_assignments_normalized(&mut self) {
        self.tag_path_index = super::path_index::TagPathIndex::build(&self.tag_assignments);
        let normalized = build_tag_assignments_normalized(
            Arc::make_mut(&mut self.tag_assignments),
            &self.auto_tag_rules,
            &self.tag_definitions,
        );
        self.tag_assignments_normalized = Arc::new(normalized);
        self.mark_tag_assignments_changed();
    }

    pub(super) fn mark_tag_assignments_changed(&mut self) {
        self.tag_assignments_epoch = self.tag_assignments_epoch.wrapping_add(1);
        self.global_search
            .invalidate_tag_assignment_dependent_results();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::file_tag::{path_has_tag, tag_ids_for_path};
    use std::path::Path;

    fn assignments_from(items: &[(&str, Vec<i64>)]) -> FxHashMap<PathBuf, Vec<i64>> {
        let mut m = FxHashMap::default();
        for (p, ids) in items {
            m.insert(PathBuf::from(p), ids.clone());
        }
        m
    }

    #[test]
    fn normalized_map_lowercases_and_merges_duplicate_casings() {
        let mut source = assignments_from(&[
            (r"C:\Users\Foo.txt", vec![1]),
            (r"c:\users\foo.txt", vec![2]),
            (r"C:/Users/Bar.txt/", vec![3]),
        ]);
        let normalized = build_tag_assignments_normalized(&mut source, &[], &FxHashMap::default());

        // Normalized keys are lowercased, separator-normalized, no trailing `/`.
        let canonical = |p: &str| {
            tag_ids_for_path(&normalized, Path::new(p))
                .map(|s| s.to_vec())
                .unwrap_or_default()
        };
        // All casings collapse into one merged entry with deduped IDs.
        let merged = canonical(r"C:\Users\Foo.txt");
        merged.iter().for_each(|id| assert!(*id == 1 || *id == 2));
        assert_eq!(merged.len(), 2);
        // Different path key -> distinct entry.
        assert_eq!(canonical(r"C:\Users\Bar.txt"), vec![3]);
    }

    #[test]
    fn path_has_tag_uses_normalized_lookup() {
        let mut source = assignments_from(&[(r"C:\Path\With\Tag.txt", vec![7])]);
        let normalized = build_tag_assignments_normalized(&mut source, &[], &FxHashMap::default());
        assert!(path_has_tag(
            &normalized,
            Path::new(r"c:\path\with\tag.txt"),
            7
        ));
        assert!(!path_has_tag(
            &normalized,
            Path::new(r"C:\Path\Untagged.txt"),
            7
        ));
    }
}
