//! Folder totals cached per directory, so a folder size does not walk the
//! whole subtree on every request.
//!
//! A cached directory's totals are combined from its children's; any change
//! to a record drops the cached totals of every directory that counts it and
//! of all their ancestors, so the next request recomputes only that path.

use std::collections::{HashMap, HashSet};

use super::VolumeIndex;

/// Smaller subtrees are cheap to walk and are not kept. Tests use a tiny
/// limit so a small tree mixes kept and recomputed directories.
const MIN_CACHED_ENTRIES: u64 = if cfg!(test) { 3 } else { 256 };
/// Bounds walks up malformed (cyclic) parent chains.
const MAX_DEPTH: usize = 4096;

/// `folder_tree_summary` totals: size, files, folders, zero-size files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub size: u64,
    pub files: u64,
    pub folders: u64,
    pub zero_size: u64,
}

impl Totals {
    fn add(&mut self, other: Totals) {
        self.size = self.size.saturating_add(other.size);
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
        (self.size, self.files, self.folders, self.zero_size)
    }
}

enum Step {
    Enter(u64),
    Exit(u64),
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
        self.subtree_totals(dir_frn).tuple()
    }

    /// Like [`folder_tree_summary`](Self::folder_tree_summary), but the
    /// contents of `excluded` directories are not counted. An excluded
    /// directory still counts as a folder.
    pub fn folder_tree_summary_excluding(
        &self,
        dir_frn: u64,
        excluded: &HashSet<u64>,
    ) -> (u64, u64, u64, u64) {
        let mut totals = self.subtree_totals(dir_frn);
        for &hidden in excluded {
            if hidden != dir_frn && self.is_outermost_excluded_below(hidden, dir_frn, excluded) {
                totals.subtract(self.subtree_totals(hidden));
            }
        }
        totals.tuple()
    }

    /// `hidden` is inside `dir_frn` with no other excluded directory between.
    fn is_outermost_excluded_below(
        &self,
        hidden: u64,
        dir_frn: u64,
        excluded: &HashSet<u64>,
    ) -> bool {
        let mut current = hidden;
        for _ in 0..MAX_DEPTH {
            let Some(record) = self.records.get(&current) else {
                return false;
            };
            let parent = Self::normalized_parent_bucket(current, record.parent_ref);
            if parent == current {
                return false;
            }
            if parent == dir_frn {
                return true;
            }
            if excluded.contains(&parent) {
                return false;
            }
            current = parent;
        }
        false
    }

    fn cached_totals(&self, dir_frn: u64) -> Option<Totals> {
        self.subtree_totals.lock().get(&dir_frn).copied()
    }

    fn subtree_totals(&self, root: u64) -> Totals {
        if let Some(totals) = self.cached_totals(root) {
            return totals;
        }
        // Totals of entered directories not yet added to their parent, and
        // whether a cycle cut them short (then they depend on where this walk
        // started and are not kept).
        let mut done: HashMap<u64, (Totals, bool)> = HashMap::new();
        let mut entered: HashSet<u64> = HashSet::new();
        let mut stack = vec![Step::Enter(root)];
        while let Some(step) = stack.pop() {
            match step {
                Step::Enter(dir) => {
                    if !entered.insert(dir) {
                        continue;
                    }
                    stack.push(Step::Exit(dir));
                    for (child, record) in self.primary_children(dir) {
                        if record.is_dir()
                            && !entered.contains(&child)
                            && self.cached_totals(child).is_none()
                        {
                            stack.push(Step::Enter(child));
                        }
                    }
                }
                Step::Exit(dir) => {
                    let (totals, partial) = self.combine_children(dir, &mut done);
                    if !partial && totals.files + totals.folders >= MIN_CACHED_ENTRIES {
                        self.subtree_totals.lock().insert(dir, totals);
                    }
                    done.insert(dir, (totals, partial));
                }
            }
        }
        done.remove(&root)
            .map(|(totals, _)| totals)
            .unwrap_or_default()
    }

    /// Totals of `dir` from its direct entries and its child directories'
    /// totals (cached, or computed in this walk and consumed here), and
    /// whether a cycle left a child directory without its contents.
    fn combine_children(
        &self,
        dir: u64,
        done: &mut HashMap<u64, (Totals, bool)>,
    ) -> (Totals, bool) {
        let mut totals = Totals::default();
        let mut partial = false;
        let Some(children) = self.children.get(dir) else {
            return (totals, partial);
        };
        for &child in children {
            let Some(record) = self.records.get(&child) else {
                continue;
            };
            let is_primary_name = Self::normalized_parent_bucket(child, record.parent_ref) == dir;
            if record.is_dir() {
                if is_primary_name {
                    totals.folders += 1;
                    if child != dir {
                        match done.remove(&child) {
                            Some((below, cut)) => {
                                totals.add(below);
                                partial |= cut;
                            }
                            None => match self.cached_totals(child) {
                                Some(below) => totals.add(below),
                                // Still being walked: a cycle back to it.
                                None => partial = true,
                            },
                        }
                    }
                }
            } else if is_primary_name || self.has_extra_hardlink_name(child, dir) {
                totals.add(Totals {
                    size: record.size,
                    files: 1,
                    folders: 0,
                    zero_size: u64::from(record.size == 0),
                });
            }
        }
        (totals, partial)
    }

    /// Drop the cached totals that count record `frn`: its own, and those of
    /// every directory holding one of its names, up to the root. Call before
    /// and after changing the record, its names or its size.
    pub(crate) fn invalidate_totals(&mut self, frn: u64) {
        if self.subtree_totals.get_mut().is_empty() {
            return;
        }
        self.subtree_totals.get_mut().remove(&frn);
        let mut parents = Vec::new();
        if let Some(record) = self.records.get(&frn) {
            parents.push(Self::normalized_parent_bucket(frn, record.parent_ref));
        }
        if let Some(extras) = self.hardlink_parents.get(&frn) {
            parents.extend(
                extras
                    .iter()
                    .map(|&parent| Self::normalized_parent_bucket(frn, parent)),
            );
        }
        for parent in parents {
            self.invalidate_totals_from(parent);
        }
    }

    /// Drop the cached totals of `dir` and all its ancestors.
    pub(super) fn invalidate_totals_from(&mut self, dir: u64) {
        let memo = self.subtree_totals.get_mut();
        if memo.is_empty() {
            return;
        }
        let mut current = dir;
        for _ in 0..MAX_DEPTH {
            memo.remove(&current);
            let Some(record) = self.records.get(&current) else {
                break;
            };
            let parent = Self::normalized_parent_bucket(current, record.parent_ref);
            if parent == current {
                break;
            }
            current = parent;
        }
    }

    pub(crate) fn clear_totals(&mut self) {
        self.subtree_totals.get_mut().clear();
    }

    /// Compute and keep the totals of the whole volume, so the first folder
    /// sizes after a start need no full walk.
    pub fn warm_totals(&self) {
        self.subtree_totals(Self::ROOT_FRN);
    }
}

#[cfg(test)]
#[path = "totals_tests.rs"]
mod tests;
