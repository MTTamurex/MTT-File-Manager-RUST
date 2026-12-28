use std::borrow::Cow;
use std::path::{Path, PathBuf};

/// Watchers can omit a DOS or UNC prefix. Keep ordinary paths borrowed for
/// version checks, and preserve the case of every directory component.
pub(in crate::infrastructure) fn listing_key(path: &Path) -> Cow<'_, Path> {
    if let Some(raw) = path.to_str() {
        if raw
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case(r"\\?\UNC\"))
        {
            return Cow::Owned(PathBuf::from(format!(r"\\{}", &raw[8..])));
        }
        if matches!(raw.get(..4), Some(r"\\?\" | r"\\.\" | r"\??\"))
            && raw.as_bytes().get(5) == Some(&b':')
            && raw.as_bytes()[4].is_ascii_alphabetic()
        {
            return Cow::Borrowed(Path::new(&raw[4..]));
        }
    }
    Cow::Borrowed(path)
}

/// Match the DOS and UNC aliases retired together by DirectoryIndex. After
/// removing the namespace, Path compares components without folding names.
#[derive(Clone, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub(super) struct DirectoryKey {
    // Keep drive-relative paths in a separate range: C: also prefixes C:\.
    rooted: bool,
    path: PathBuf,
}

impl DirectoryKey {
    pub(super) fn new(path: &Path) -> Self {
        let path = listing_key(path).into_owned();
        Self {
            rooted: path.has_root(),
            path,
        }
    }

    pub(super) fn contains(&self, key: &Self) -> bool {
        self.rooted == key.rooted && key.path.starts_with(&self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::super::DirectoryCache;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    #[test]
    fn namespace_aliases_share_order_and_eviction_but_never_replay_another_spelling() {
        for (a, b) in [
            (r"\\?\c:\Data", r"C:\Data"),
            (r"\\.\C:\Data", "c:/Data/"),
            (r"\??\C:\Data", r"C:\\.\Data"),
            (r"\\?\UNC\server\share\Data", r"\\server\share\Data"),
            (r"\\?\unc\server\share\Data", r"\\server\share\Data"),
        ] {
            let (a, b) = (PathBuf::from(a), PathBuf::from(b));
            let cache = DirectoryCache::new();
            let order = cache.publication_order(&a);
            assert!(Arc::ptr_eq(&order, &cache.publication_order(&b)));
            cache.put(a.clone(), vec![]);
            assert!(cache.get(&a).is_some());
            assert!(cache.get(&b).is_none());
            assert!(cache.cached_at_ms(&b).is_none());
            cache.put(b.clone(), vec![]);
            assert!(cache.get(&a).is_none());
            assert!(cache.get(&b).is_some());
            assert_eq!(cache.stats(), (1, 0));
            assert!(cache.put_if_current(a, None, || true));
            assert_eq!(cache.stats(), (0, 0));
        }
    }

    #[test]
    fn alias_subtree_removal_preserves_siblings_case_and_drive_relative_paths() {
        for (watched, stored) in [
            (r"C:\Data", r"\\?\c:\Data"),
            (r"\\?\UNC\server\share\Data", r"\\server\share\Data"),
        ] {
            let cache = DirectoryCache::new();
            let stored = PathBuf::from(stored);
            let other = [
                stored.with_file_name("Data2"),
                stored.with_file_name("data"),
            ];
            let child = stored.join("child");
            for path in [&stored, &child, &other[0], &other[1]] {
                cache.put(path.clone(), vec![]);
            }
            cache.invalidate_children(Path::new(watched));
            assert_eq!(cache.stats(), (2, 0));
            assert!(other.iter().all(|path| cache.get(path).is_some()));
        }

        let cache = DirectoryCache::new();
        let relative = PathBuf::from("C:");
        let root = PathBuf::from(r"C:\");
        for path in [&root, &relative, &root.join("Data"), &relative.join("Data")] {
            cache.put(path.clone(), vec![]);
        }
        assert_eq!(cache.stats(), (4, 0));
        assert!(!Arc::ptr_eq(
            &cache.publication_order(&relative),
            &cache.publication_order(&root),
        ));
        cache.invalidate_children(&relative);
        assert_eq!(cache.stats(), (2, 0));
        assert!(cache.get(&root).is_some());
        assert!(cache.get(&root.join("Data")).is_some());
    }
}
