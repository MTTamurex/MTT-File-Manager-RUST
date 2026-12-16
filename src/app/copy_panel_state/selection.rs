//! Display-only metadata, retained for the lifetime of one MTT selection.
use crate::app::ImageViewerApp;
use crate::domain::file_entry::FileEntry;
use crate::infrastructure::copy_engine::CopyOperation;
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

const INLINE_ROW_LIMIT: usize = 2048;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Item {
    pub is_dir: bool,
    pub size: Option<u64>,
}

impl From<&FileEntry> for Item {
    fn from(entry: &FileEntry) -> Self {
        // The file view treats archives as navigable, but displays their file size.
        let is_dir = entry.is_dir && !entry.is_archive();
        Self {
            is_dir,
            size: (!is_dir).then_some(entry.size),
        }
    }
}

pub(crate) type Items = FxHashMap<PathBuf, Item>;

// A job already owns the entire selection. Sharing it avoids cloning a large
// batch on the UI thread while the renderer looks up its display metadata.
pub(crate) enum Sources {
    Job(Arc<CopyOperation>),
    Drag(Vec<PathBuf>),
}

impl Sources {
    fn paths(&self) -> &[PathBuf] {
        match self {
            Self::Job(operation) => &operation.sources,
            Self::Drag(paths) => paths,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Snapshot(Arc<OnceLock<Items>>);

impl Snapshot {
    pub fn items(&self) -> Option<&Items> {
        self.0.get()
    }

    pub fn capture(app: &ImageViewerApp, sources: Sources) -> Self {
        let mut listings = Vec::new();
        let mut include = |items: &Arc<Vec<FileEntry>>, all: &Arc<Vec<FileEntry>>| {
            listings.push(items.clone());
            if all.len() > items.len() {
                listings.push(all.clone());
            }
        };
        include(&app.items, &app.all_items);
        if let Some(other) = &app.dual_panel_inactive_state {
            include(&other.items, &other.all_items);
        }
        if let Some(parent) = sources.paths().first().and_then(|path| path.parent()) {
            // The drag may have activated a different tab before the drop.
            for (index, tab) in app.tab_manager.tabs.iter().enumerate() {
                if index != app.tab_manager.active_tab && Path::new(&tab.path) == parent {
                    include(&tab.items, &tab.all_items);
                }
            }
            listings.extend(app.miller_columns.get_arc(parent));
        }

        let results = Self::search_items(&app.global_search);
        Self::from_listings(&app.ui_ctx, sources, listings, results)
    }

    fn search_items(search: &crate::app::global_search_state::GlobalSearchState) -> Items {
        let mut results = Items::default();
        if search.active || search.suspended_for_drag {
            for &index in &search.selected_indices {
                let Some(row) = search.result(index) else {
                    continue;
                };
                // A search result's zero can also mean that the index has no size.
                let size = if row.is_dir {
                    None
                } else if row.size > 0 {
                    Some(row.size)
                } else {
                    search.size_cache.peek(&row.full_path).copied().flatten()
                };
                results.insert(
                    row.full_path.clone().into(),
                    Item {
                        is_dir: row.is_dir,
                        size,
                    },
                );
            }
        }
        results
    }

    pub(crate) fn from_listings(
        ctx: &eframe::egui::Context,
        sources: Sources,
        listings: Vec<Arc<Vec<FileEntry>>>,
        results: Items,
    ) -> Self {
        let snapshot = Self::default();
        // Do one pass over loaded rows, never one pass per item or per frame.
        // Only the selected paths and their small display values survive it.
        let rows = listings.iter().map(|list| list.len()).sum::<usize>() + sources.paths().len();
        let collect = move || {
            let mut missing: FxHashSet<&Path> =
                sources.paths().iter().map(PathBuf::as_path).collect();
            let mut found = Items::default();
            for entry in listings.iter().flat_map(|list| list.iter()) {
                if missing.remove(entry.path.as_path()) {
                    found.insert(entry.path.clone(), Item::from(entry));
                    if missing.is_empty() {
                        break;
                    }
                }
            }
            found.extend(
                results
                    .into_iter()
                    .filter(|(path, _)| missing.contains(path.as_path())),
            );
            found
        };
        if rows > INLINE_ROW_LIMIT {
            let output = snapshot.0.clone();
            let ctx = ctx.clone();
            rayon::spawn(move || {
                let _ = output.set(collect());
                ctx.request_repaint();
            });
        } else {
            let _ = snapshot.0.set(collect());
        }
        snapshot
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::global_search_state::GlobalSearchState;
    use crate::domain::file_entry::SyncStatus;
    use crate::infrastructure::copy_engine::CopyRuntime;
    use std::sync::mpsc;

    #[test]
    fn large_selection_keeps_only_matches_after_the_source_listing_is_replaced() {
        let ctx = eframe::egui::Context::default();
        let listing = Arc::new(
            (0..10_000)
                .map(|index| {
                    let name = format!("file-{index}.txt");
                    FileEntry {
                        path: Path::new("source").join(&name),
                        name,
                        is_dir: false,
                        size: index,
                        modified: 1,
                        created: None,
                        folder_cover: None,
                        drive_info: None,
                        sync_status: SyncStatus::None,
                        is_hidden: false,
                        recycle_bin: None,
                    }
                })
                .collect::<Vec<_>>(),
        );
        let runtime = CopyRuntime::default();
        let paths = [9999, 0, 5000].map(|index| listing[index].path.clone());
        let job = runtime.start_move(paths.to_vec(), "target".into());
        let snapshot = Snapshot::from_listings(
            &ctx,
            Sources::Job(job.operation.clone()),
            vec![listing],
            Items::default(),
        );
        let items = snapshot.0.wait();
        assert_eq!(items.len(), 3);
        for (path, size) in paths.iter().zip([9999, 0, 5000]) {
            assert_eq!(items[path].size, Some(size));
        }
    }

    #[test]
    fn search_distinguishes_empty_files_from_missing_sizes_and_preserves_their_type() {
        let mut search = GlobalSearchState::new(mpsc::channel().0, mpsc::channel().1);
        search.active = true;
        for index in 0..3 {
            let name = format!("file-{index}.txt");
            search.results.push(mtt_search_protocol::SearchResultItem {
                full_path: format!("source/{name}"),
                name,
                is_dir: false,
                size: 0,
            });
            search.selected_indices.insert(index);
        }
        search.size_cache.put("source/file-0.txt".into(), Some(0));
        let paths = ["source/file-0.txt", "source/file-1.txt"].map(PathBuf::from);
        let snapshot = Snapshot::from_listings(
            &eframe::egui::Context::default(),
            Sources::Drag(paths.to_vec()),
            vec![],
            Snapshot::search_items(&search),
        );
        let items = snapshot.items().unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.values().all(|item| !item.is_dir));
        assert_eq!(items[&paths[0]].size, Some(0));
        assert_eq!(items[&paths[1]].size, None);
    }
}
