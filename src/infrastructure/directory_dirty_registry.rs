use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use super::directory_cache::listing_key;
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
    version: Option<u64>,
    was_dirty: bool,
    changed: AtomicBool,
}

impl DirectoryObservation {
    /// An acknowledgement uses the case-sensitive listing key.
    pub(crate) fn version(&self) -> Option<u64> {
        self.version
    }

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
        self.version(path).is_some()
    }

    pub(crate) fn observe(&self, path: &Path) -> Arc<DirectoryObservation> {
        let key = PathBuf::from(normalize_tag_path_key(path));
        let listing = listing_key(path);
        let mut state = self.inner.lock();
        let observation = Arc::new(DirectoryObservation {
            version: state.entries.get(listing.as_ref()).copied(),
            was_dirty: state.dirty_spellings.contains_key(&key),
            key,
            changed: AtomicBool::new(false),
        });
        state.observations.retain(|weak| weak.strong_count() > 0);
        state.observations.push(Arc::downgrade(&observation));
        observation
    }

    pub fn mark_dirty(&self, path: &Path) -> u64 {
        self.mark_change(path, false)
    }

    /// A removed directory also invalidates scans already reading its children.
    /// Keep acknowledgements per listing; no need to enumerate the subtree.
    pub(crate) fn mark_dirty_recursive(&self, path: &Path) -> u64 {
        self.mark_change(path, true)
    }

    fn mark_change(&self, path: &Path, recursive: bool) -> u64 {
        let listing = listing_key(path).into_owned();
        let mut state = self.inner.lock();
        let next_version = state.next_version.saturating_add(1);
        state.next_version = next_version;
        let added = state.entries.insert(listing, next_version).is_none();
        if added || !state.observations.is_empty() {
            let key = PathBuf::from(normalize_tag_path_key(path));
            state.observations.retain(|weak| {
                let Some(observation) = weak.upgrade() else {
                    return false;
                };
                if observation.key != key && !(recursive && observation.key.starts_with(&key)) {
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
        let listing = listing_key(path);
        self.inner.lock().entries.get(listing.as_ref()).copied()
    }

    pub fn clear_dirty_if_version(&self, path: &Path, expected_version: Option<u64>) -> bool {
        let Some(expected_version) = expected_version else {
            return false;
        };
        let listing = listing_key(path);
        let mut state = self.inner.lock();
        if state.entries.get(listing.as_ref()).copied() != Some(expected_version) {
            return false;
        }
        state.clear(&listing);
        true
    }

    pub fn clear_dirty(&self, path: &Path) {
        self.inner.lock().clear(&listing_key(path));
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
    fn watcher_and_namespace_share_a_version_without_merging_case_distinct_paths() {
        for (watched, scanned) in [
            (r"C:\Folder", r"\\?\C:\Folder"),
            (r"C:\Folder", r"\??\C:\Folder"),
            (r"C:\Folder", r"\\.\C:\Folder"),
            (r"\\server\share\Folder", r"\\?\UNC\server\share\Folder"),
        ] {
            let registry = DirectoryDirtyRegistry::new();
            let watched = Path::new(watched);
            let scanned = Path::new(scanned);
            let version = registry.mark_dirty(watched);
            let read = registry.observe(scanned);
            assert_eq!(read.version(), Some(version));
            assert!(!registry.is_dirty(&scanned.with_file_name("folder")));
            assert!(registry.clear_dirty_if_version(scanned, read.version()));
            assert!(!registry.observe(watched).was_dirty());
            registry.mark_dirty(scanned);
            assert!(read.changed() && registry.is_dirty(watched));
        }
    }

    #[test]
    fn alternate_separators_and_dot_share_the_publication_guard() {
        let registry = DirectoryDirtyRegistry::new();
        let cache = crate::infrastructure::directory_cache::DirectoryCache::new();
        let path = Path::new(r"C:\Data\Folder");
        let alias = Path::new(r"C:\Data\\.\Folder");
        let order = cache.publication_order(path);
        assert!(Arc::ptr_eq(&order, &cache.publication_order(alias)));
        let scan = registry.observe(path);
        let version = registry.mark_dirty(alias);
        assert_eq!(registry.version(path), Some(version));
        assert!(registry.clear_dirty_if_version(path, Some(version)));
        assert!(!cache.put_if_current(path.to_owned(), Some(Vec::new()), || !scan.changed()));
    }

    #[test]
    fn only_live_reads_of_the_changed_directory_are_invalidated() {
        let registry = DirectoryDirtyRegistry::new();
        let path = Path::new(r"D:\Folder\Árvore");
        let first = registry.observe(path);
        let second = registry.observe(Path::new("d:/folder/árvore/"));
        let other = registry.observe(Path::new(r"D:\Folder\Árvore2"));
        let version = registry.clone().mark_dirty(path);
        let fresh = registry.observe(path);
        assert_eq!(fresh.version(), Some(version));
        assert_eq!(second.version(), None);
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
        let alternate = registry.observe(alias);
        assert!(alternate.was_dirty());
        assert_eq!(alternate.version(), None);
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
    fn recursive_removal_rejects_in_flight_descendants_only() {
        let registry = DirectoryDirtyRegistry::new();
        let root = Path::new(r"C:\Data\Folder");
        let child = registry.observe(Path::new("c:/data/folder/child"));
        let sibling = registry.observe(Path::new(r"C:\Data\Folder2\child"));
        registry.mark_dirty(root);
        assert!(!child.changed());
        let removed = registry.mark_dirty_recursive(root);
        assert!(registry.clear_dirty_if_version(root, Some(removed)));
        assert!(child.changed());
        assert!(!sibling.changed());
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
