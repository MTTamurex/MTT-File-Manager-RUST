//! Per-volume recursive totals. Every directory with contents has an entry;
//! absent entries are exactly zero. Access restrictions are applied at read
//! time and never become part of the shared totals.

mod rollup;
mod update;

use std::collections::{HashMap, HashSet};

use super::{directory_chain, VolumeIndex};

pub(super) struct DirectoryTotals {
    values: HashMap<u64, Totals>,
    /// Malformed cycles have no bottom-up order; only these use a guarded walk.
    cyclic: HashSet<u64>,
}

impl DirectoryTotals {
    fn get(&self, dir: u64) -> Totals {
        self.values.get(&dir).copied().unwrap_or_default()
    }
}

/// `folder_tree_summary` totals: size, files, folders, zero-size files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Totals {
    // Clamp only the public result: after an overflow a shrink or exclusion
    // must be able to recover the exact remaining size.
    size: u128,
    files: u64,
    folders: u64,
    zero_size: u64,
}

impl Totals {
    fn file(size: u64) -> Self {
        Self {
            size: size.into(),
            files: 1,
            folders: 0,
            zero_size: u64::from(size == 0),
        }
    }

    fn add(&mut self, other: Totals) {
        self.size += other.size;
        self.files += other.files;
        self.folders += other.folders;
        self.zero_size += other.zero_size;
    }

    fn subtract(&mut self, other: Totals) {
        self.size = self.size.saturating_sub(other.size);
        self.files = self.files.saturating_sub(other.files);
        self.folders = self.folders.saturating_sub(other.folders);
        self.zero_size = self.zero_size.saturating_sub(other.zero_size);
    }

    fn tuple(self) -> (u64, u64, u64, u64) {
        (
            self.size.min(u64::MAX.into()) as u64,
            self.files,
            self.folders,
            self.zero_size,
        )
    }
}

/// Disjoint hidden subtrees below each listable child of a single parent.
#[derive(Default)]
pub(crate) struct ChildExclusions(HashMap<u64, Vec<u64>>);

impl ChildExclusions {
    pub(crate) fn for_child(&self, child: u64) -> &[u64] {
        self.0.get(&child).map(Vec::as_slice).unwrap_or_default()
    }
}

impl VolumeIndex {
    /// Recursive totals of `dir_frn`: `(total_size, file_count, folder_count,
    /// zero_size_count)`. `folder_count` excludes `dir_frn` itself. Like
    /// Explorer, a hardlinked file is counted once per name. A directory is
    /// entered only through its primary name; a cycle counts as a folder
    /// without contents.
    ///
    /// Reparse-point directories are entered too: a junction or symlink has
    /// no children in the MFT (its contents live under the target) and adds
    /// nothing, while cloud folders (OneDrive) hold real children that count,
    /// as in Explorer.
    pub fn folder_tree_summary(&self, dir_frn: u64) -> (u64, u64, u64, u64) {
        self.summary_without_roots(dir_frn, std::iter::empty())
    }

    /// Estimate permission work without starting a volume rollup or walking
    /// a malformed cycle on the request thread.
    pub(crate) fn cached_subfolder_count(&self, dir: u64) -> Option<u64> {
        if let Some(table) = self.subtree_totals.get() {
            return (!table.cyclic.contains(&dir)).then(|| table.get(dir).folders);
        }
        self.children
            .get(dir)
            .unwrap_or_default()
            .is_empty()
            .then_some(0)
    }

    /// Like [`folder_tree_summary`](Self::folder_tree_summary), but the
    /// contents of `excluded` directories are not counted. An excluded
    /// directory still counts as a folder.
    pub fn folder_tree_summary_excluding(
        &self,
        dir_frn: u64,
        excluded: &HashSet<u64>,
    ) -> (u64, u64, u64, u64) {
        let roots = excluded
            .iter()
            .copied()
            .filter(|&hidden| self.excluded_branch(hidden, dir_frn, excluded).is_some());
        self.summary_without_roots(dir_frn, roots)
    }

    /// Grouping already verified ancestry and discarded nested exclusions.
    pub(crate) fn child_summary(
        &self,
        child: u64,
        groups: &ChildExclusions,
    ) -> (u64, u64, u64, u64) {
        self.summary_without_roots(child, groups.for_child(child).iter().copied())
    }

    fn summary_without_roots(
        &self,
        dir_frn: u64,
        roots: impl Iterator<Item = u64>,
    ) -> (u64, u64, u64, u64) {
        let table = self.directory_totals();
        if table.cyclic.contains(&dir_frn) {
            return self.walk_cycle(dir_frn, roots.collect()).tuple();
        }
        let mut totals = table.get(dir_frn);
        for hidden in roots {
            totals.subtract(table.get(hidden));
        }
        totals.tuple()
    }

    /// Partition a user's restrictions in a single pass for sibling queries.
    /// Only the requested branches will need their hidden totals subtracted.
    pub(crate) fn exclusions_by_child(
        &self,
        parent: u64,
        excluded: &HashSet<u64>,
    ) -> ChildExclusions {
        let mut groups = ChildExclusions::default();
        for &hidden in excluded {
            if let Some(child) = self.excluded_branch(hidden, parent, excluded) {
                // Directly denied children are rejected before measurement.
                if child != hidden {
                    groups.0.entry(child).or_default().push(hidden);
                }
            }
        }
        groups
    }

    /// Direct child below `dir_frn` containing `hidden`, unless another
    /// exclusion already hides it. The directory itself is checked by the caller.
    fn excluded_branch(&self, hidden: u64, dir_frn: u64, excluded: &HashSet<u64>) -> Option<u64> {
        if hidden == dir_frn {
            return None;
        }
        let mut current = hidden;
        for parent in directory_chain(&self.records, hidden).skip(1) {
            if parent == dir_frn {
                return Some(current);
            }
            if excluded.contains(&parent) {
                return None;
            }
            current = parent;
        }
        None
    }

    fn directory_totals(&self) -> &DirectoryTotals {
        self.subtree_totals
            .get_or_init(|| DirectoryTotals::build(self))
    }

    /// Visit the same names as the summary. Hidden entries must not consume
    /// the repair budget; a visible hardlink may still supply the same file.
    pub(crate) fn zero_size_candidates(
        &self,
        dir: u64,
        excluded: Option<&HashSet<u64>>,
        limit: usize,
    ) -> Vec<u64> {
        if limit == 0 {
            return Vec::new();
        }
        let totals = self.directory_totals();
        let mut candidates = Vec::new();
        let mut stack = vec![dir];
        let mut visited = HashSet::new();
        let mut files = HashSet::new();
        while let Some(parent) = stack.pop() {
            if !visited.insert(parent) {
                continue;
            }
            for &child in self.children.get(parent).unwrap_or_default() {
                let Some(record) = self.records.get(&child) else {
                    continue;
                };
                let primary = Self::primary_parent(child, record) == Some(parent);
                if record.is_dir() {
                    if primary
                        && !excluded.is_some_and(|hidden| hidden.contains(&child))
                        && (totals.get(child).zero_size != 0 || totals.cyclic.contains(&child))
                    {
                        stack.push(child);
                    }
                } else if record.size == 0
                    && (primary || self.has_extra_hardlink_name(child, parent))
                    && files.insert(child)
                {
                    candidates.push(child);
                    if candidates.len() == limit {
                        return candidates;
                    }
                }
            }
        }
        candidates
    }

    /// Bulk loads can replace every record. Defer the single build until
    /// warming or the first read, whichever arrives first.
    pub(crate) fn clear_totals(&mut self) {
        self.subtree_totals.take();
    }

    /// Compute and keep the totals of the whole volume, so the first folder
    /// sizes after a start need no full walk.
    pub fn warm_totals(&self) {
        self.directory_totals();
    }
}

#[cfg(test)]
#[path = "totals_tests.rs"]
mod tests;
