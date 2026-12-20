use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use crate::domain::file_tag::normalize_tag_path_key;
use parking_lot::Mutex;

#[derive(Clone, Default)]
pub struct DirectoryDirtyRegistry {
    inner: Arc<Mutex<RegistryState>>,
}

#[derive(Default)]
struct RegistryState {
    entries: HashMap<PathBuf, u64>,
    // Scans acknowledge exact paths independently. Observers need to know
    // whether any spelling of the same directory still has a pending change.
    dirty_spellings: HashMap<PathBuf, usize>,
    next_version: u64,
    observations: Vec<Weak<DirectoryObservation>>,
}

impl RegistryState {
    fn clear(&mut self, path: &Path) {
        if self.entries.remove(path).is_some() {
            let key = PathBuf::from(normalize_tag_path_key(path));
            if let Some(count) = self.dirty_spellings.get_mut(&key) {
                *count -= 1;
                if *count == 0 {
                    self.dirty_spellings.remove(&key);
                }
            }
        }
    }
}

/// A pending or cached read must see the next change even if another reader
/// has already acknowledged it. Dropping the read releases its path.
pub(crate) struct DirectoryObservation {
    key: PathBuf,
    was_dirty: bool,
    changed: AtomicBool,
}

impl DirectoryObservation {
    /// A panel listing can already be stale when a new reader subscribes.
    pub(crate) fn was_dirty(&self) -> bool {
        self.was_dirty
    }

    pub(crate) fn changed(&self) -> bool {
        self.changed.load(Ordering::Relaxed)
    }
}

impl DirectoryDirtyRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_dirty(&self, path: &Path) -> bool {
        self.inner.lock().entries.contains_key(path)
    }

    pub(crate) fn observe(&self, path: &Path) -> Arc<DirectoryObservation> {
        let key = PathBuf::from(normalize_tag_path_key(path));
        let mut state = self.inner.lock();
        let observation = Arc::new(DirectoryObservation {
            was_dirty: state.dirty_spellings.contains_key(&key),
            key,
            changed: AtomicBool::new(false),
        });
        state.observations.retain(|weak| weak.strong_count() > 0);
        state.observations.push(Arc::downgrade(&observation));
        observation
    }

    pub fn mark_dirty(&self, path: &Path) -> u64 {
        let mut state = self.inner.lock();
        let next_version = state.next_version.saturating_add(1);
        state.next_version = next_version;
        let added = state
            .entries
            .insert(path.to_path_buf(), next_version)
            .is_none();
        if added || !state.observations.is_empty() {
            let key = PathBuf::from(normalize_tag_path_key(path));
            state.observations.retain(|weak| {
                let Some(observation) = weak.upgrade() else {
                    return false;
                };
                if observation.key != key {
                    return true;
                }
                observation.changed.store(true, Ordering::Relaxed);
                false
            });
            if added {
                *state.dirty_spellings.entry(key).or_default() += 1;
            }
        }
        next_version
    }

    pub fn version(&self, path: &Path) -> Option<u64> {
        self.inner.lock().entries.get(path).copied()
    }

    pub fn clear_dirty_if_version(&self, path: &Path, expected_version: Option<u64>) -> bool {
        let Some(expected_version) = expected_version else {
            return false;
        };
        let mut state = self.inner.lock();
        if state.entries.get(path).copied() != Some(expected_version) {
            return false;
        }
        state.clear(path);
        true
    }

    pub fn clear_dirty(&self, path: &Path) {
        self.inner.lock().clear(path);
    }

    /// Number of currently tracked dirty entries (for diagnostics only).
    pub fn len(&self) -> usize {
        self.inner.lock().entries.len()
    }

    /// Returns `true` if no dirty entries are tracked.
    pub fn is_empty(&self) -> bool {
        self.inner.lock().entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_live_reads_of_the_changed_directory_are_invalidated() {
        let registry = DirectoryDirtyRegistry::new();
        let path = Path::new(r"D:\Folder\Árvore");
        let first = registry.observe(path);
        let second = registry.observe(Path::new("d:/folder/árvore/"));
        let other = registry.observe(Path::new(r"D:\Folder\Árvore2"));
        let version = registry.clone().mark_dirty(path);
        let fresh = registry.observe(path);
        assert!(registry.clear_dirty_if_version(path, Some(version)));
        assert!(registry.is_empty());
        assert!(!first.was_dirty());
        assert!(fresh.was_dirty());
        assert!(first.changed() && second.changed());
        assert!(!other.changed() && !fresh.changed());
        drop(other);
        registry.mark_dirty(path);
        assert!(fresh.changed());
        assert!(registry.inner.lock().observations.is_empty());
    }

    #[test]
    fn an_observation_recognizes_an_existing_change_with_different_case() {
        let registry = DirectoryDirtyRegistry::new();
        let path = Path::new(r"D:\Folder\Árvore");
        let alias = Path::new("d:/folder/árvore/");
        registry.mark_dirty(path);
        let version = registry.mark_dirty(path);
        assert!(registry.observe(alias).was_dirty());
        assert!(!registry
            .observe(Path::new(r"D:\Folder\Árvore2"))
            .was_dirty());
        registry.mark_dirty(alias);
        assert!(registry.clear_dirty_if_version(path, Some(version)));
        assert!(registry.observe(path).was_dirty());
        registry.clear_dirty(alias);
        assert!(!registry.observe(alias).was_dirty());
    }

    #[test]
    fn older_scan_cannot_clear_newer_dirty_version() {
        let registry = DirectoryDirtyRegistry::new();
        let path = Path::new(r"D:\Source");
        let old_version = registry.mark_dirty(path);
        let new_version = registry.mark_dirty(path);

        assert!(!registry.clear_dirty_if_version(path, Some(old_version)));
        assert_eq!(registry.version(path), Some(new_version));
        assert!(registry.clear_dirty_if_version(path, Some(new_version)));
        assert!(!registry.is_dirty(path));
    }

    #[test]
    fn scan_started_clean_cannot_clear_later_invalidation() {
        let registry = DirectoryDirtyRegistry::new();
        let path = Path::new(r"D:\Source");
        let version_at_scan_start = registry.version(path);
        let invalidation_version = registry.mark_dirty(path);

        assert!(!registry.clear_dirty_if_version(path, version_at_scan_start));
        assert_eq!(registry.version(path), Some(invalidation_version));
    }

    #[test]
    fn dirty_versions_are_not_reused_after_clear() {
        let registry = DirectoryDirtyRegistry::new();
        let path = Path::new(r"D:\Source");
        let first_version = registry.mark_dirty(path);
        assert!(registry.clear_dirty_if_version(path, Some(first_version)));

        let second_version = registry.mark_dirty(path);

        assert_ne!(first_version, second_version);
        assert!(!registry.clear_dirty_if_version(path, Some(first_version)));
        assert_eq!(registry.version(path), Some(second_version));
    }
}
