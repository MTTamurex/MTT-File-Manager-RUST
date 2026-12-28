use super::super::dual_panel_events::folder_key_for_match;
use crate::domain::file_entry::FileEntry;
use identity::keys;
use rustc_hash::{FxHashMap, FxHashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod identity;

fn named(key: PathBuf, path: &Path) -> (PathBuf, Option<OsString>) {
    (key, path.file_name().map(OsString::from))
}

#[derive(Default)]
struct Candidate {
    row: Option<(PathBuf, usize)>,
    ambiguous: bool,
    deleted: bool,
    confirmed: bool,
}

impl Candidate {
    fn observe(&mut self, path: &Path, index: usize) {
        match &self.row {
            Some((first, _)) => self.ambiguous |= first != path,
            None => self.row = Some((path.to_owned(), index)),
        }
    }

    fn unique_index(&self) -> Option<usize> {
        self.row
            .as_ref()
            .map(|row| row.1)
            .filter(|_| !self.ambiguous)
    }

    fn matches_deletion(&self) -> bool {
        self.deleted && !self.ambiguous
    }
}

#[derive(Default)]
struct Targets<'a> {
    search_base: Option<&'a Path>,
    exact: FxHashSet<&'a Path>,
    names: FxHashMap<(PathBuf, Option<OsString>), Candidate>,
    aliases: FxHashMap<PathBuf, Candidate>,
}

impl Targets<'_> {
    fn request(&mut self, path: &Path, deleted: bool) {
        let (key, path) = keys(path, self.search_base);
        let name = named(key.clone(), &path);
        self.names.entry(name).or_default().deleted |= deleted;
        self.aliases.entry(key).or_default().deleted |= deleted;
    }

    fn observe(&mut self, path: &Path, index: usize) {
        let (key, path) = keys(path, self.search_base);
        if let Some(alias) = self.aliases.get_mut(&key) {
            alias.observe(&path, index);
            if let Some(name) = self.names.get_mut(&named(key, &path)) {
                name.observe(&path, index);
                alias.confirmed |= name.deleted;
            }
        }
    }

    fn observe_selection(&mut self, path: &Path) {
        let (key, path) = keys(path, self.search_base);
        let Some(alias) = self.aliases.get_mut(&key) else {
            return;
        };
        let listed = alias.row.as_ref().and_then(|(row, _)| row.file_name());
        if alias.matches_deletion() && listed.is_some() {
            let name = named(key, &path);
            if self.names.get(&name).is_some_and(|name| name.deleted) {
                alias.confirmed = true;
            } else if listed == path.file_name() {
                // The selection identifies the surviving spelling itself.
                alias.deleted = false;
            }
        }
    }

    fn contains(&self, path: &Path) -> bool {
        if self.exact.contains(path) {
            return true;
        }
        let (key, path) = keys(path, self.search_base);
        let Some(alias) = self.aliases.get(&key) else {
            return false;
        };
        alias.matches_deletion()
            || self
                .names
                .get(&named(key, &path))
                .is_some_and(Candidate::matches_deletion)
    }

    fn unique_alias(&self, path: &Path) -> Option<usize> {
        let (key, path) = keys(path, self.search_base);
        let alias = self.aliases.get(&key)?;
        self.names
            .get(&named(key, &path))?
            .unique_index()
            .or_else(|| alias.unique_index())
    }
}

#[derive(Default)]
pub(super) struct Removed {
    pub(super) rows: bool,
    pub(super) selected_file: bool,
}

pub(super) fn remove(
    paths: &[PathBuf],
    completed: bool,
    search_base: Option<&str>,
    all: &mut Arc<Vec<FileEntry>>,
    visible: &mut Arc<Vec<FileEntry>>,
    multi: &mut FxHashSet<PathBuf>,
    selected: &mut Option<FileEntry>,
    focus: &mut Option<usize>,
    anchor: &mut Option<usize>,
) -> Removed {
    if paths.is_empty() {
        return Removed::default();
    }
    // Resolve only the batch and the focused path. A filtered-out exact row
    // in `all` must win over a case variant in the old visible snapshot.
    let shared = Arc::ptr_eq(all, visible);
    let base = search_base.map(|base| folder_key_for_match(Path::new(base)));
    let mut deleted = Targets {
        search_base: base.as_deref(),
        ..Targets::default()
    };
    for path in paths {
        if deleted.exact.insert(path) {
            deleted.request(path, true);
        }
    }
    let selection = selected.as_ref().map(FileEntry::path);
    if let Some(path) = selection {
        deleted.request(path, false);
    }
    let mut exact_focus = None;
    let other = if shared { &[][..] } else { all.as_slice() };
    for (index, item) in visible.iter().chain(other).enumerate() {
        // Search names already identify the entire relative path. A raw match
        // in `all` must not hide its equivalent visible namespace spelling.
        if base.is_none() && exact_focus.is_none() && selection == Some(item.path()) {
            exact_focus = Some(index);
        }
        deleted.observe(item.path(), index);
    }
    let focused = selection.or_else(|| focus.and_then(|i| visible.get(i)).map(FileEntry::path));
    if let Some(path) = focused {
        deleted.observe_selection(path);
    }
    if completed || base.is_some() {
        let anchored = anchor.and_then(|i| visible.get(i)).map(FileEntry::path);
        for path in multi.iter().map(PathBuf::as_path).chain(anchored) {
            deleted.observe_selection(path);
        }
        // A search can omit the requested spelling even on first progress.
        // A replay can also leave only its sibling. Require confirmation
        // before removing a listed variant; still retire stale selections.
        for alias in deleted.aliases.values_mut() {
            alias.deleted &= alias.row.is_none() || alias.confirmed;
        }
    }
    // Check before make_mut so an unrelated batch never clones a snapshot.
    let matches = |item: &FileEntry| deleted.contains(item.path());
    let remove_visible = visible.iter().any(matches);
    let remove_all = !shared && all.iter().any(matches);
    let selected_file = selection.is_some_and(|path| deleted.contains(path));
    if selected_file {
        *selected = None;
        *focus = None;
    } else if let Some(path) = selection {
        if remove_visible || remove_all {
            *focus = exact_focus
                .or_else(|| deleted.unique_alias(path))
                .filter(|&index| index < visible.len());
        }
    }
    multi.retain(|path| !deleted.contains(path));

    if remove_all {
        Arc::make_mut(all).retain(|item| !matches(item));
    }
    if remove_visible {
        if shared {
            // Release our second reference before editing the shared listing.
            *all = Arc::default();
        }
        let old_focus = focus.take();
        let old_anchor = anchor.take();
        let mut original = 0;
        let mut retained = 0;
        Arc::make_mut(visible).retain(|item| {
            let index = original;
            original += 1;
            if matches(item) {
                return false;
            }
            if old_focus == Some(index) {
                *focus = Some(retained);
            }
            if old_anchor == Some(index) {
                *anchor = Some(retained);
            }
            retained += 1;
            true
        });
        if shared {
            *all = Arc::clone(visible);
        }
    }
    Removed {
        rows: remove_all || remove_visible,
        selected_file,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::file_entry::SyncStatus;

    mod case_variants;
    mod subtree;

    fn entry(path: &str) -> FileEntry {
        FileEntry {
            path: path.into(),
            name: Path::new(path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            is_dir: false,
            size: 12,
            modified: 0,
            created: None,
            folder_cover: None,
            drive_info: None,
            sync_status: SyncStatus::None,
            is_hidden: false,
            recycle_bin: None,
        }
    }

    #[test]
    fn shared_listing_drops_aliases_without_focusing_the_next_row() {
        let relative = r"D:Folder\file.txt";
        let other = "d:/Folder/./Other.txt";
        let mut all = Arc::new(vec![
            entry(relative),
            entry("d:/folder/./file.txt"),
            entry(r"\\server\share\Data\\Ítem.txt"),
            entry(other),
        ]);
        let mut visible = all.clone();
        let mut multi: FxHashSet<_> = visible.iter().map(|item| item.path.clone()).collect();
        let mut selected = Some(entry(r"\\?\D:\FOLDER\FILE.TXT"));
        let mut focus = Some(1);
        let mut anchor = Some(3);
        let removed = remove(
            &[
                r"D:\Folder\file.txt".into(),
                r"\\.\D:\Folder\file.txt".into(),
                r"\\?\UNC\SERVER\share\Data\.\ítem.txt".into(),
            ],
            false,
            None,
            &mut all,
            &mut visible,
            &mut multi,
            &mut selected,
            &mut focus,
            &mut anchor,
        );
        assert!(removed.rows && removed.selected_file);
        assert!(Arc::ptr_eq(&all, &visible));
        assert_eq!(visible.len(), 2);
        assert_eq!(visible[0].path.as_os_str(), relative);
        assert_eq!(visible[1].path.as_os_str(), other);
        assert!(selected.is_none());
        assert_eq!((focus, anchor), (None, Some(1)));
        assert_eq!(multi.len(), 2);
        assert!(visible.iter().all(|item| multi.contains(&item.path)));
    }

    #[test]
    fn visible_only_deletion_during_reload_preserves_unrelated_selection() {
        let mut all = Arc::new(vec![entry(r"D:\Folder\fresh.txt")]);
        let untouched = all.clone();
        let mut visible = Arc::new(vec![
            entry("d:/folder/./file.txt"),
            entry("d:/folder/other.txt"),
        ]);
        let previous = visible.clone();
        let mut multi: FxHashSet<PathBuf> = [
            r"\??\D:\Folder\FILE.txt",
            "d:/folder/other.txt",
            r"D:\Elsewhere\file.txt",
        ]
        .into_iter()
        .map(PathBuf::from)
        .collect();
        let mut selected = Some(entry(r"D:\Folder\\OTHER.txt"));
        selected.as_mut().unwrap().size = 99;
        let mut focus = Some(1);
        let mut anchor = Some(0);
        let removed = remove(
            &[r"D:\Folder\file.txt".into()],
            false,
            None,
            &mut all,
            &mut visible,
            &mut multi,
            &mut selected,
            &mut focus,
            &mut anchor,
        );
        assert!(removed.rows && !removed.selected_file);
        assert!(Arc::ptr_eq(&all, &untouched));
        assert_eq!(previous.len(), 2);
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].path.as_os_str(), "d:/folder/other.txt");
        let selected = selected.unwrap();
        assert_eq!(selected.path.as_os_str(), r"D:\Folder\\OTHER.txt");
        assert_eq!(selected.size, 99);
        assert_eq!((focus, anchor), (Some(0), None));
        assert_eq!(multi.len(), 2);
        assert!(multi.contains(&visible[0].path));
        assert!(multi.contains(Path::new(r"D:\Elsewhere\file.txt")));
    }

    #[test]
    fn independent_listings_remap_index_only_focus_and_remove_the_anchor() {
        let mut all = Arc::new(vec![entry("folder/a.txt"), entry("folder/keep.txt")]);
        let mut visible = Arc::new(vec![
            entry("folder/b.txt"),
            entry("folder/keep.txt"),
            entry("folder/a.txt"),
        ]);
        let mut focus = Some(1);
        let mut anchor = Some(2);
        let removed = remove(
            &[r"folder\.\A.txt".into(), r"folder\\b.txt".into()],
            false,
            None,
            &mut all,
            &mut visible,
            &mut FxHashSet::default(),
            &mut None,
            &mut focus,
            &mut anchor,
        );
        assert!(removed.rows && !removed.selected_file);
        assert_eq!((all.len(), visible.len()), (1, 1));
        assert_eq!(all[0].path, visible[0].path);
        assert_eq!((focus, anchor), (Some(0), None));
    }

    #[test]
    fn selection_cleanup_alone_does_not_report_a_listing_change() {
        let mut all = Arc::new(vec![entry("folder/keep.txt")]);
        let mut visible = all.clone();
        let snapshot = all.clone();
        let mut selected = Some(entry("folder/./gone.txt"));
        let mut multi = FxHashSet::default();
        multi.insert(PathBuf::from("folder/GONE.txt"));
        multi.insert(visible[0].path.clone());
        let mut focus = None;
        let mut anchor = Some(0);
        let removed = remove(
            &[r"folder\gone.txt".into()],
            true,
            None,
            &mut all,
            &mut visible,
            &mut multi,
            &mut selected,
            &mut focus,
            &mut anchor,
        );
        assert!(!removed.rows && removed.selected_file);
        assert!(Arc::ptr_eq(&all, &snapshot) && Arc::ptr_eq(&visible, &snapshot));
        assert!(selected.is_none() && focus.is_none());
        assert_eq!(anchor, Some(0));
        assert_eq!(multi.len(), 1);
        assert!(multi.contains(&visible[0].path));
    }
}
