//! Restricts a search to one folder and everything below it (`SubtreeQuery`).

use std::collections::HashMap;

use super::{directory_chain, VolumeIndex};

/// The folder a search is limited to, resolved on one volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SubtreeScope {
    pub(crate) drive: char,
    pub(crate) root_frn: u64,
}

impl SubtreeScope {
    /// Resolves `root` on `index`, or `None` when the index does not know the
    /// folder (or the path is on another volume).
    pub(crate) fn resolve(index: &VolumeIndex, root: &str) -> Option<Self> {
        let drive = root.chars().next()?.to_ascii_uppercase();
        if drive != index.drive_letter.to_ascii_uppercase() {
            return None;
        }
        let root_frn = index.resolve_path_to_frn(root)?;
        Some(Self { drive, root_frn })
    }

    pub(crate) fn covers_whole_volume(&self) -> bool {
        self.root_frn == VolumeIndex::ROOT_FRN
    }

    /// Whether a record whose primary parent is `parent_ref` lies below the
    /// root. `cache` remembers the answer for every directory walked through,
    /// so each directory is climbed at most once per scan.
    pub(crate) fn contains_parent(
        &self,
        index: &VolumeIndex,
        parent_ref: u64,
        cache: &mut HashMap<u64, bool>,
    ) -> bool {
        if self.covers_whole_volume() {
            return true;
        }
        let start = if parent_ref == 0 {
            VolumeIndex::ROOT_FRN
        } else {
            parent_ref
        };
        let mut walked = Vec::new();
        let mut inside = false;
        // No depth cutoff: a valid path of any length reaches the root, and
        // the chain itself ends on a corrupt parent cycle.
        for current in directory_chain(&index.records, start) {
            if current == self.root_frn {
                inside = true;
                break;
            }
            if let Some(&known) = cache.get(&current) {
                inside = known;
                break;
            }
            walked.push(current);
        }
        for frn in walked {
            cache.insert(frn, inside);
        }
        inside
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_index::IndexState;

    fn tree() -> VolumeIndex {
        let mut index = VolumeIndex::empty('C');
        index.state = IndexState::Ready;
        let root = VolumeIndex::ROOT_FRN;
        assert!(index.insert_record(10, "Projects", root, true, false));
        assert!(index.insert_record(11, "Alpha", 10, true, false));
        assert!(index.insert_record(12, "Deep", 11, true, false));
        assert!(index.insert_record(20, "Other", root, true, false));
        index
    }

    #[test]
    fn resolves_folder_paths_case_insensitively_on_its_own_volume() {
        let index = tree();
        let scope = SubtreeScope::resolve(&index, r"c:\projects\ALPHA").unwrap();
        assert_eq!(scope.root_frn, 11);
        assert_eq!(scope.drive, 'C');
        assert!(SubtreeScope::resolve(&index, r"D:\Projects").is_none());
        assert!(SubtreeScope::resolve(&index, r"C:\Missing").is_none());
    }

    #[test]
    fn contains_direct_and_nested_children_only() {
        let index = tree();
        let scope = SubtreeScope::resolve(&index, r"C:\Projects").unwrap();
        let mut cache = HashMap::new();
        assert!(scope.contains_parent(&index, 10, &mut cache));
        assert!(scope.contains_parent(&index, 12, &mut cache));
        assert!(!scope.contains_parent(&index, 20, &mut cache));
        assert!(!scope.contains_parent(&index, VolumeIndex::ROOT_FRN, &mut cache));
        assert_eq!(cache.get(&12), Some(&true));
        assert_eq!(cache.get(&20), Some(&false));
    }

    #[test]
    fn folders_deeper_than_any_fixed_limit_stay_inside_the_scope() {
        let mut index = tree();
        let mut parent = 12;
        for frn in 100..500 {
            assert!(index.insert_record(frn, "d", parent, true, false));
            parent = frn;
        }
        let scope = SubtreeScope::resolve(&index, r"C:\Projects").unwrap();
        assert!(scope.contains_parent(&index, parent, &mut HashMap::new()));
        let other = SubtreeScope::resolve(&index, r"C:\Other").unwrap();
        assert!(!other.contains_parent(&index, parent, &mut HashMap::new()));
    }

    #[test]
    fn a_parent_cycle_ends_the_walk_outside_the_scope() {
        let mut index = tree();
        let scope = SubtreeScope::resolve(&index, r"C:\Projects\Alpha").unwrap();
        // Corrupt snapshot: Projects now claims to live below Deep.
        index.records.get_mut(&10).unwrap().parent_ref = 12;
        let mut cache = HashMap::new();
        assert!(!scope.contains_parent(&index, 20, &mut cache));
        assert!(scope.contains_parent(&index, 12, &mut cache));
        let deep = SubtreeScope {
            drive: 'C',
            root_frn: 20,
        };
        assert!(!deep.contains_parent(&index, 12, &mut HashMap::new()));
    }

    #[test]
    fn volume_root_covers_everything() {
        let index = tree();
        let scope = SubtreeScope::resolve(&index, r"C:\").unwrap();
        assert!(scope.covers_whole_volume());
        assert!(scope.contains_parent(&index, 20, &mut HashMap::new()));
    }
}
