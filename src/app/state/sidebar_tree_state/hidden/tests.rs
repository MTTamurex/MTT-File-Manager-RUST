use super::super::LoadResult;
use super::{FolderNode, ListingView, SidebarTreeState};
use crate::domain::file_entry::{FileEntry, SyncStatus};
use crate::infrastructure::directory_cache::DirectoryCache;
use std::path::Path;
use std::sync::Arc;

fn child(parent: &Path, hidden: bool) -> FileEntry {
    let name = if hidden { ".hidden" } else { "visible" };
    FileEntry {
        path: parent.join(name),
        name: name.into(),
        is_dir: true,
        size: 0,
        modified: 0,
        created: None,
        folder_cover: None,
        drive_info: None,
        sync_status: SyncStatus::None,
        is_hidden: hidden,
        recycle_bin: None,
    }
}

#[test]
fn late_visible_only_publication_cannot_supply_a_tree_showing_hidden_folders() {
    let cache = Arc::new(DirectoryCache::new());
    let mut tree = SidebarTreeState::new(cache.clone());
    let path = Path::new("folder");
    tree.set_show_hidden(true);
    for entries in [Vec::new(), vec![child(path, false)]] {
        cache.put(path.to_owned(), entries);
        assert!(tree.cached_children(path).is_none());
    }
    let full = ListingView {
        show_hidden: true,
        cloud: crate::infrastructure::onedrive::is_cloud_sync_path(path),
    };
    assert!(cache.put_listing(
        path.to_owned(),
        Some(vec![child(path, false), child(path, true)]),
        Some(full),
        || true,
    ));
    tree.toggle_expand(path);
    assert_eq!(tree.get_children(path).unwrap().len(), 2);
    tree.set_show_hidden(false);
    let visible = tree.get_children(path).unwrap();
    assert_eq!(visible.len(), 1);
    assert!(!visible[0].is_hidden);
    assert!(tree.is_expanded(path));
}

#[test]
fn late_sidebar_results_cannot_consume_a_new_request_for_the_same_directory() {
    let mut tree = SidebarTreeState::new(Arc::new(DirectoryCache::new()));
    let path = Path::new("folder");
    tree.loading.insert(path.to_owned());
    let old = tree.tx.clone();
    let empty = || LoadResult {
        parent: path.to_owned(),
        children: Some(Vec::new()),
    };
    old.send(empty()).unwrap();
    tree.set_show_hidden(true);
    assert!(!tree.is_loading(path));

    // Simulate the replacement request without touching the filesystem.
    tree.expanded.insert(path.to_owned());
    tree.loading.insert(path.to_owned());
    let current = tree.tx.clone();
    tree.set_show_hidden(true);
    assert!(old.send(empty()).is_err());
    assert!(!tree.poll_loaded());
    assert!(tree.is_loading(path) && tree.is_expanded(path));
    current
        .send(LoadResult {
            parent: path.to_owned(),
            children: Some(vec![FolderNode {
                path: path.join(".hidden"),
                name: ".hidden".into(),
                is_hidden: true,
                has_subfolders: None,
            }]),
        })
        .unwrap();
    assert!(tree.poll_loaded());
    assert!(tree.get_children(path).unwrap()[0].is_hidden);
}
