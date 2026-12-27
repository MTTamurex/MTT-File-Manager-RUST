//! A permission snapshot and its most recently requested sibling grouping.

use std::collections::HashSet;
use std::ops::Deref;
use std::sync::Arc;

use parking_lot::Mutex;

use crate::file_index::{ChildExclusions, VolumeIndex};

/// Clones share a grouping only within this exact set of access decisions.
/// Rebuilding a scope, applying a delta or walking below a denied ancestor
/// creates a new snapshot, even if the resulting FRNs happen to be identical.
#[derive(Clone, Default)]
pub(crate) struct RestrictedDirs(Arc<Snapshot>);

#[derive(Default)]
struct Snapshot {
    ids: HashSet<u64>,
    last: Mutex<Option<Grouping>>,
}

struct Grouping {
    parent: u64,
    version: (u64, u64),
    branches: Arc<ChildExclusions>,
}

impl Deref for RestrictedDirs {
    type Target = HashSet<u64>;

    fn deref(&self) -> &Self::Target {
        &self.0.ids
    }
}

impl RestrictedDirs {
    pub(super) fn same_snapshot(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn new(ids: HashSet<u64>) -> Self {
        Self(Arc::new(Snapshot {
            ids,
            last: Mutex::default(),
        }))
    }

    /// Called under the index read guard, after validating the live probes.
    /// Only directory membership is shared; totals are read anew per query.
    pub(crate) fn by_child(&self, index: &VolumeIndex, parent: u64) -> Arc<ChildExclusions> {
        let version = index.exclusion_version();
        let mut last = self.0.last.lock();
        if let Some(group) = last.as_ref() {
            if group.parent == parent && group.version == version {
                return group.branches.clone();
            }
        }
        let branches = Arc::new(index.exclusions_by_child(parent, self));
        *last = Some(Grouping {
            parent,
            version,
            branches: branches.clone(),
        });
        branches
    }
}
