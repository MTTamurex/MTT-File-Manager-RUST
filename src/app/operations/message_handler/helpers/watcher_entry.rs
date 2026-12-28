use crate::application::sorting::filter_items_opt_with_tags;
use crate::domain::file_entry::FileEntry;
use crate::domain::file_tag::{normalize_tag_path_key, normalize_tag_path_text};
use crate::infrastructure::windows::directory_entry_filter::should_include_directory_entry;
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, INVALID_FILE_ATTRIBUTES,
};

mod parents;
pub(super) use parents::rename_parents;

pub(super) fn listing_ready(loading: bool, pending_clear: bool, has_error: bool) -> bool {
    // A timed-out stream can resume: it clears `loading` and sets a load error.
    !loading && !pending_clear && !has_error
}

pub(super) fn entry_matcher(path: &Path) -> impl Fn(&Path) -> bool {
    let key = PathBuf::from(normalize_tag_path_key(path));
    let name = key
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    move |candidate: &Path| {
        // Reject different filenames before building a full key for a row.
        let Some(expected) = name.as_deref() else {
            return false;
        };
        // A verbatim path can expose a forward slash as part of the leaf.
        if let Some(leaf) = candidate.file_name() {
            let leaf = leaf.to_string_lossy();
            if !leaf.eq_ignore_ascii_case(expected)
                && !leaf.contains('/')
                && (leaf.is_ascii() || leaf.to_lowercase() != expected)
            {
                return false;
            }
        }
        // Path equality handles repeated separators and interior `.` components.
        Path::new(&normalize_tag_path_key(candidate)) == key
    }
}

fn same_leaf(left: &Path, right: &Path) -> bool {
    if left
        .file_name()
        .is_some_and(|name| right.file_name() == Some(name))
    {
        return true;
    }
    // Verbatim paths can include `/` in the final component. Resolve those
    // separators without folding the spelling of the filename.
    let (Some(left), Some(right)) = (left.to_str(), right.to_str()) else {
        return false;
    };
    Path::new(&normalize_tag_path_text(left)).file_name()
        == Path::new(&normalize_tag_path_text(right)).file_name()
}

pub(super) struct ResolvedEntry<M> {
    pub(super) index: Option<usize>,
    pub(super) matches: M,
}

// A case-only match could be a sibling. Only enumeration can decide whether
// to add a new row in that case. Keep looking for an exact leaf first.
fn resolve<'a>(
    path: &'a Path,
    all: &[FileEntry],
    visible: &[FileEntry],
) -> Option<ResolvedEntry<impl Fn(&Path) -> bool + 'a>> {
    let alias = entry_matcher(path);
    let mut sibling = false;
    let index = all.iter().position(|item| {
        if !alias(&item.path) {
            return false;
        }
        if same_leaf(path, &item.path) {
            return true;
        }
        sibling = true;
        false
    });
    // A previous snapshot can still be visible while the lists diverge.
    if index.is_none() && !sibling && !std::ptr::eq(all, visible) {
        sibling = visible
            .iter()
            .any(|item| alias(&item.path) && !same_leaf(path, &item.path));
    }
    if index.is_none() && sibling {
        return None;
    }
    Some(ResolvedEntry {
        index,
        matches: move |candidate: &Path| alias(candidate) && same_leaf(path, candidate),
    })
}

pub(super) fn resolve_creation<'a>(
    panel: &str,
    path: &'a Path,
    read_attributes: impl FnOnce(&Path) -> Option<u32>,
    show_hidden: bool,
    all: &[FileEntry],
    visible: &[FileEntry],
) -> Option<(EntryAttributes, ResolvedEntry<impl Fn(&Path) -> bool + 'a>)> {
    if !parents::same_parent(panel, path) {
        return None;
    }
    let attributes = classify(path, read_attributes(path)?, show_hidden)?;
    Some((attributes, resolve(path, all, visible)?))
}

pub(super) fn resolve_rename<'a>(
    old: &'a Path,
    new: &'a Path,
    all: &[FileEntry],
    visible: &[FileEntry],
) -> Option<[ResolvedEntry<impl Fn(&Path) -> bool + 'a>; 2]> {
    Some([resolve(old, all, visible)?, resolve(new, all, visible)?])
}

#[cfg(any(test, feature = "notify-watcher"))]
pub(super) fn preserve_rows_on_tag_move(panel: &str, old: &Path, new: &Path) -> bool {
    // The watcher owns both parent listings, including any deferred for reload.
    super::super::panel_tab_cache::is_filesystem_panel_path(panel)
        && rename_parents(panel, old, new).is_none_or(|[source, destination]| source || destination)
}

pub(super) struct RenameSelection {
    pub(super) focused: bool,
    pub(super) anchored: bool,
    pub(super) multiple: bool,
}

impl RenameSelection {
    // Use the visible spelling of the destination, which may already be
    // listed or filtered out.
    pub(super) fn restore(
        self,
        items: &[FileEntry],
        matches_new: impl Fn(&Path) -> bool,
        selected_item: &mut Option<usize>,
        selected_file: &mut Option<FileEntry>,
        anchor: &mut Option<usize>,
        multi: &mut FxHashSet<PathBuf>,
    ) {
        if !self.focused && !self.anchored && !self.multiple {
            return;
        }
        let index = items.iter().position(|item| matches_new(&item.path));
        if self.multiple {
            if let Some(i) = index {
                multi.insert(items[i].path.clone());
            }
        }
        if self.anchored {
            *anchor = index;
        }
        if self.focused {
            *selected_item = index;
            *selected_file = index.map(|i| items[i].clone());
        }
    }
}

pub(super) fn remove_visible_row(
    items: &mut Arc<Vec<FileEntry>>,
    multi_selection: &mut FxHashSet<PathBuf>,
    selected_item: &mut Option<usize>,
    selection_anchor: &mut Option<usize>,
    matches: impl Fn(&Path) -> bool,
) {
    multi_selection.retain(|path| !matches(path));
    let Some(index) = items.iter().position(|item| matches(&item.path)) else {
        return;
    };
    Arc::make_mut(items).remove(index);
    // The remaining rows keep their order and their original paths.
    for position in [selected_item, selection_anchor] {
        match *position {
            Some(i) if i == index => *position = None,
            Some(i) if i > index => *position = Some(i - 1),
            _ => {}
        }
    }
}

pub(super) struct EntryAttributes {
    pub(super) include: bool,
    pub(super) is_directory: bool,
    pub(super) is_hidden: bool,
}

impl EntryAttributes {
    pub(super) fn apply_to(&self, entry: &mut FileEntry) {
        // Archives are navigable but keep the size of the underlying file.
        entry.is_dir = self.is_directory || entry.is_archive();
        entry.is_hidden = self.is_hidden;
    }
}

pub(super) fn classify(path: &Path, attributes: u32, show_hidden: bool) -> Option<EntryAttributes> {
    if attributes == INVALID_FILE_ATTRIBUTES {
        return None;
    }
    let name = path.file_name()?.to_string_lossy();
    Some(EntryAttributes {
        include: should_include_directory_entry(&name, attributes, show_hidden),
        is_directory: attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
        is_hidden: attributes & FILE_ATTRIBUTE_HIDDEN.0 != 0,
    })
}

pub(super) fn matches_filters(
    entry: &FileEntry,
    query: &str,
    tag_ids: Option<&[i64]>,
    assignments: &FxHashMap<String, Vec<i64>>,
) -> bool {
    filter_items_opt_with_tags(std::slice::from_ref(entry), query, tag_ids, assignments)
        .is_none_or(|items| !items.is_empty())
}

#[cfg(test)]
mod case_tests;

#[cfg(test)]
mod tests {
    use super::parents::belongs_to_panel;
    use super::*;
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_SYSTEM};

    #[test]
    fn created_entries_follow_directory_visibility_and_keep_the_hidden_bit() {
        let hidden = FILE_ATTRIBUTE_HIDDEN.0;
        let system = FILE_ATTRIBUTE_SYSTEM.0;
        for show_hidden in [false, true] {
            for is_dir in [false, true] {
                for (bits, include) in [
                    (0, true),
                    (hidden, show_hidden),
                    (system, false),
                    (hidden | system, false),
                ] {
                    let attributes = if is_dir {
                        bits | FILE_ATTRIBUTE_DIRECTORY.0
                    } else if bits == 0 {
                        FILE_ATTRIBUTE_NORMAL.0
                    } else {
                        bits
                    };
                    let entry =
                        classify(Path::new("folder/.entry"), attributes, show_hidden).unwrap();
                    assert_eq!(entry.include, include);
                    assert_eq!(entry.is_directory, is_dir);
                    assert_eq!(entry.is_hidden, bits & hidden != 0);
                }
            }
        }
    }

    #[test]
    fn reserved_names_are_filtered_but_missing_attributes_require_reload() {
        for name in [
            "Desktop.ini",
            "Thumbs.db",
            "$Recycle.Bin",
            "System Volume Information",
        ] {
            let path = Path::new("folder").join(name);
            let entry = classify(&path, FILE_ATTRIBUTE_NORMAL.0, true).unwrap();
            assert!(!entry.include);
        }
        assert!(classify(Path::new("file.txt"), INVALID_FILE_ATTRIBUTES, true).is_none());
    }

    pub(super) fn entry(path: &str) -> FileEntry {
        FileEntry {
            path: path.into(),
            name: Path::new(path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            is_dir: false,
            size: 1234,
            modified: 0,
            created: None,
            folder_cover: None,
            drive_info: None,
            sync_status: crate::domain::file_entry::SyncStatus::None,
            is_hidden: false,
            recycle_bin: None,
        }
    }

    #[test]
    fn archive_keeps_file_size_and_must_pass_both_view_filters() {
        let mut entry = entry("folder/file.TAR.GZ");
        let attributes = classify(&entry.path, FILE_ATTRIBUTE_HIDDEN.0, true).unwrap();
        attributes.apply_to(&mut entry);
        assert!(entry.is_dir && entry.is_hidden);
        assert_eq!(entry.size, 1234);

        let mut tags = FxHashMap::default();
        assert!(matches_filters(&entry, "", None, &tags));
        assert!(!matches_filters(&entry, "file", Some(&[1]), &tags));
        let key = crate::domain::file_tag::normalize_tag_path_key(&entry.path);
        tags.insert(key, vec![2]);
        assert!(matches_filters(&entry, "file", Some(&[1, 2]), &tags));
        assert!(!matches_filters(&entry, "other", Some(&[1, 2]), &tags));
    }

    #[test]
    fn only_the_destination_panel_accepts_the_renamed_entry() {
        let destination = Path::new(r"C:\Destination\file.txt");
        assert!(!belongs_to_panel(r"C:\Source", destination));
        assert!(belongs_to_panel("c:/destination/", destination));
        assert!(belongs_to_panel("C:", Path::new(r"C:\file.txt")));
        assert!(!belongs_to_panel("C:", Path::new(r"C:file.txt")));
    }

    #[test]
    fn joined_rows_match_the_same_local_and_unc_spellings_as_the_panel() {
        let check = |event: &str, views: &[&str]| {
            let event = Path::new(event);
            let matches = entry_matcher(event);
            for &view in views {
                let row = Path::new(view).join("ITEM.txt");
                assert!(belongs_to_panel(view, event), "{view}");
                assert!(matches(&row), "{view}");
                assert!(entry_matcher(&row)(event), "{view}");
            }
        };
        check(
            r"D:\Data\Folder\item.txt",
            &[
                "d:/data/Folder/",
                r"D:\Data\.\Folder",
                r"D:\\Data\Folder",
                r"\\?\D:\Data\Folder",
                r"\\.\D:\Data\Folder",
                r"\??\D:\Data\Folder",
            ],
        );
        check(
            r"\\server\share\Data\Folder\item.txt",
            &[
                "//SERVER/share/Data/Folder/",
                r"\\server\share\Data\.\Folder",
                r"\\server\share\Data\\Folder",
                r"\\?\UNC\server\share\Data\Folder",
            ],
        );
        check(r"Data\Folder\item.txt", &["data/./Folder"]);
        check(r"D:Folder\item.txt", &[r"d:folder"]);
    }

    #[test]
    fn removing_an_alias_preserves_other_paths_and_selection() {
        let matches = entry_matcher(Path::new(r"D:\Folder\Ítem.txt"));
        let mut items = Arc::new(vec![
            entry("d:/folder/./ítem.TXT"),
            entry("D:/Folder/other.txt"),
        ]);
        let mut selected = Some(1);
        let mut anchor = Some(0);
        let mut paths: FxHashSet<_> = items.iter().map(|item| item.path.clone()).collect();
        for other in [
            r"D:Folder\ítem.txt",
            r"Folder\ítem.txt",
            r"D:\Other\ítem.txt",
        ] {
            assert!(!matches(Path::new(other)));
            paths.insert(other.into());
        }
        remove_visible_row(&mut items, &mut paths, &mut selected, &mut anchor, matches);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].path.as_os_str(), "D:/Folder/other.txt");
        assert_eq!((selected, anchor), (Some(0), None));
        assert_eq!(paths.len(), 4);
        assert!(!paths.contains(Path::new("d:/folder/./ítem.TXT")));
    }

    #[test]
    fn rename_uses_the_visible_spelling_and_preserves_an_unrelated_anchor() {
        let old = entry_matcher(Path::new(r"\\server\share\Folder\old.txt"));
        let new = entry_matcher(Path::new(r"\\?\UNC\server\share\Folder\new.txt"));
        let mut items = Arc::new(vec![
            entry("//SERVER/share/./Folder/OLD.txt"),
            entry("//SERVER/share/Folder/other.txt"),
        ]);
        let mut file = Some(items[0].clone());
        let mut selected = Some(0);
        let mut anchor = Some(1);
        let mut paths: FxHashSet<_> = items.iter().map(|item| item.path.clone()).collect();
        let selection = RenameSelection {
            focused: old(&file.as_ref().unwrap().path),
            anchored: old(&items[1].path),
            multiple: paths.iter().any(|path| old(path)),
        };
        remove_visible_row(&mut items, &mut paths, &mut selected, &mut anchor, old);
        let target = "//SERVER/share/Folder/NEW.txt";
        Arc::make_mut(&mut items).push(entry(target));
        selection.restore(
            &items,
            new,
            &mut selected,
            &mut file,
            &mut anchor,
            &mut paths,
        );
        assert_eq!((selected, anchor), (Some(1), Some(0)));
        assert_eq!(file.unwrap().path.as_os_str(), target);
        assert_eq!(paths.len(), 2);
        assert!(items.iter().all(|item| paths.contains(&item.path)));
    }

    #[test]
    fn filtered_rename_does_not_replace_an_unrelated_preview() {
        let items = [entry("folder/other.txt")];
        let mut file = Some(items[0].clone());
        let mut selected = Some(0);
        let mut anchor = None;
        let mut paths = FxHashSet::default();
        paths.insert(items[0].path.clone());
        RenameSelection {
            focused: false,
            anchored: true,
            multiple: true,
        }
        .restore(
            &items,
            entry_matcher(Path::new("folder/filtered.txt")),
            &mut selected,
            &mut file,
            &mut anchor,
            &mut paths,
        );
        assert_eq!(selected, Some(0));
        assert_eq!(file.unwrap().path, items[0].path);
        assert_eq!(anchor, None);
        assert_eq!(paths.len(), 1);
        assert!(paths.contains(&items[0].path));
    }

    #[test]
    fn streaming_paused_and_failed_listings_require_reload() {
        assert!(listing_ready(false, false, false));
        assert!(!listing_ready(true, false, false));
        assert!(!listing_ready(false, true, false));
        assert!(!listing_ready(false, false, true));
    }
}
