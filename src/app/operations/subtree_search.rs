//! The toolbar filters the current listing or searches a whole folder tree
//! in a virtual "search results in <folder>" view.

use crate::app::dual_panel::ActivePanel;
use crate::app::state::ImageViewerApp;
use crate::app::subtree_search_state::{RestoredResult, SearchReveal};
use crate::domain::file_entry::{GroupMode, SortMode};
use crate::domain::file_tag::normalize_tag_path_key;
use crate::domain::special_paths::{
    is_virtual_path, search_base_from_view_path, search_id_from_view_path, search_view_path,
};
use rust_i18n::t;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Typing pause before a folder search starts.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);

// A recursive search can contain a namesake in a subfolder. Only a direct
// child can be selected when the original folder is loaded again.
fn restored_search_path(base: &str, result: &Path) -> Option<PathBuf> {
    let folder = super::folder_loading::tab_listing_path(base);
    let parent = result.parent()?;
    if parent != folder.as_ref()
        && normalize_tag_path_key(parent) != normalize_tag_path_key(&folder)
    {
        return None;
    }
    Some(folder.join(result.file_name()?))
}

impl ImageViewerApp {
    /// "Search results in <folder>" for a search view path.
    pub(crate) fn search_view_display_name(&self, path: &str) -> Option<String> {
        let base = search_base_from_view_path(path)?;
        let folder = Path::new(base)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| base.to_owned());
        Some(t!("search_view.title", folder = folder).to_string())
    }

    /// Whether the active search view stopped at the result limit.
    pub(crate) fn search_view_truncated(&self) -> bool {
        search_id_from_view_path(&self.navigation_state.current_path)
            .and_then(|id| self.subtree_search.searches.get(&id))
            .is_some_and(|search| search.truncated.load(Ordering::Relaxed))
    }

    /// Reacts to an edit of the toolbar search text.
    pub(crate) fn on_local_search_changed(&mut self) {
        self.subtree_search.restored = None;
        let empty = self.search_query.trim().is_empty();
        if empty {
            self.subtree_search.due = None;
            if let Some(base) = search_base_from_view_path(&self.navigation_state.current_path) {
                // Navigation clears the selection and changes the generation.
                // Bind the request to the reopened folder before its rows arrive.
                let target = self
                    .selected_file
                    .as_ref()
                    .filter(|item| self.multi_selection.contains(item.path()))
                    .and_then(|item| restored_search_path(base, item.path()));
                self.leave_search_view();
                if let Some(path) = target {
                    self.subtree_search.restored = Some(RestoredResult {
                        owner: self.search_owner(),
                        path,
                        projection: None,
                    });
                }
                return;
            }
        }

        self.filter_items();
        if empty || !self.local_search_include_subfolders {
            return;
        }
        let in_search_view =
            search_id_from_view_path(&self.navigation_state.current_path).is_some();
        if !in_search_view && is_virtual_path(&self.navigation_state.current_path) {
            // This PC, Recycle Bin and tag views keep the plain filter.
            return;
        }
        self.subtree_search.due = Some(Instant::now() + SEARCH_DEBOUNCE);
        self.ui_ctx.request_repaint_after(SEARCH_DEBOUNCE);
    }

    fn search_owner(&self) -> (usize, ActivePanel, usize) {
        (
            self.tab_manager.active().id,
            self.dual_panel_active,
            self.generation,
        )
    }

    fn search_listing_pending(&self) -> bool {
        self.is_loading_folder || self.items_rebuild_in_flight || self.pending_items_rebuild
    }

    pub(crate) fn reveal_local_search_selection(&mut self) {
        self.scroll_to_selected = true;
        if self.search_listing_pending()
            || matches!(self.sort_mode, SortMode::Column(_) | SortMode::Size)
            || matches!(self.group_mode, GroupMode::Column(_))
        {
            if let Some(item) = &self.selected_file {
                self.subtree_search.restored = Some(RestoredResult {
                    owner: self.search_owner(),
                    path: item.path.clone(),
                    projection: Some(Arc::downgrade(&self.group_projection)),
                });
            }
        }
    }

    pub(crate) fn refresh_search_reveal(&mut self) {
        if self.in_inactive_panel_context || self.subtree_search.restored.is_none() {
            return;
        }
        match self.subtree_search.next_reveal(
            self.search_owner(),
            self.selected_file.as_ref().map(|item| item.path()),
            self.search_listing_pending(),
            &self.group_projection,
        ) {
            Some(SearchReveal::Select(path)) => {
                if !self.select_item_by_path(&path) {
                    self.subtree_search.restored = None;
                }
            }
            Some(SearchReveal::Scroll) => self.scroll_to_selected = true,
            None => {}
        }
    }

    /// Enter in the search box searches without waiting for the debounce.
    pub(crate) fn submit_local_search(&mut self) {
        if self.subtree_search.due.take().is_some() {
            self.run_subtree_search();
        }
    }

    /// Starts a debounced search once it is due. Called every frame.
    pub(crate) fn poll_subtree_search(&mut self) {
        self.subtree_search.cancel_reveal_on_input(&self.ui_ctx);
        let Some(due) = self.subtree_search.due else {
            return;
        };
        let now = Instant::now();
        if now < due {
            self.ui_ctx.request_repaint_after(due - now);
            return;
        }
        self.subtree_search.due = None;
        self.run_subtree_search();
    }

    pub(crate) fn toggle_local_search_subfolders(&mut self) {
        self.local_search_include_subfolders = !self.local_search_include_subfolders;
        self.save_preferences();
        let query = self.search_query.clone();
        if self.local_search_include_subfolders {
            if !query.trim().is_empty() && !is_virtual_path(&self.navigation_state.current_path) {
                self.run_subtree_search();
            }
            return;
        }
        self.subtree_search.due = None;
        if search_id_from_view_path(&self.navigation_state.current_path).is_some() {
            // Back to filtering the folder itself with the same text.
            self.leave_search_view();
            self.search_query = query;
            self.filter_items();
        }
    }

    fn run_subtree_search(&mut self) {
        let query = self.search_query.trim().to_owned();
        if query.is_empty() {
            return;
        }
        let current = self.navigation_state.current_path.clone();
        if let Some(id) = search_id_from_view_path(&current) {
            if let Some(search) = self.subtree_search.searches.get_mut(&id) {
                if search.query != query {
                    search.query = query;
                    self.setup_search_view();
                }
                return;
            }
        }
        if is_virtual_path(&current) {
            return;
        }
        let id = self.subtree_search.add(query);
        self.navigate_to(&search_view_path(id, &current));
    }

    fn leave_search_view(&mut self) {
        if let Some(base) = search_base_from_view_path(&self.navigation_state.current_path) {
            let base = base.to_owned();
            self.navigate_to(&base);
        }
    }

    /// Opens the folder that holds a search result, with the result selected.
    pub(crate) fn open_item_location(&mut self, path: &Path) {
        let Some(parent) = path.parent() else {
            return;
        };
        self.pending_select_path = Some(path.to_path_buf());
        self.navigate_to(&parent.to_string_lossy());
    }

    /// Searches again after items moved, so results show their new paths.
    pub(crate) fn rerun_search_view(&mut self) {
        if search_id_from_view_path(&self.navigation_state.current_path).is_some() {
            self.setup_search_view();
        }
    }

    /// Loads the search view at the current path; called by folder loading.
    pub(crate) fn setup_search_view(&mut self) {
        let path = self.navigation_state.current_path.clone();
        let Some(base) = search_base_from_view_path(&path).map(str::to_owned) else {
            return;
        };
        let search = search_id_from_view_path(&path)
            .and_then(|id| self.subtree_search.searches.get(&id))
            .map(|search| (search.query.clone(), search.truncated.clone()));
        let Some((query, truncated)) = search else {
            // A search from history or a restored session that is gone.
            self.navigate_to(&base);
            return;
        };

        self.bump_folder_load_generation();
        self.invalidate_active_items_rebuild();
        self.navigation_state.path_input = self.search_view_display_name(&path).unwrap_or_default();
        self.navigation_state.is_computer_view = false;
        self.navigation_state.is_recycle_bin_view = false;
        self.active_tag_filter = None;
        self.search_query = query.clone();
        self.clear_listing_for_navigation();
        self.total_items = 0;
        self.is_loading_folder = true;
        self.folder_load_error = None;
        self.pending_all_items_clear = false;
        self.hold_visible_items_until_load_complete = false;
        self.pending_items_rebuild = false;
        self.pending_items_count = 0;
        self.loading_started_at = Instant::now();
        self.loaded_path = path;
        truncated.store(false, Ordering::Relaxed);

        crate::workers::subtree_search_worker::spawn(
            crate::workers::subtree_search_worker::SubtreeSearchJob {
                generation: self.generation,
                base: base.into(),
                query,
                show_hidden: self.show_hidden_files,
                generation_tracker: self.folder_load_generation.clone(),
                sender: self.file_entry_sender.clone(),
                truncated,
                global_search: self.global_search.sender.clone(),
                ui_ctx: self.ui_ctx.clone(),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_recursive_search_only_restores_a_result_listed_in_the_original_folder() {
        let base = r"C:\Folder";
        let result = Path::new(r"C:\Folder\File.txt");
        assert_eq!(restored_search_path(base, result).as_deref(), Some(result));
        assert_eq!(
            restored_search_path(base, Path::new(r"\\?\C:\folder\File.txt")).as_deref(),
            Some(result)
        );
        assert_eq!(
            restored_search_path(base, Path::new(r"C:\Folder\Subfolder\File.txt")),
            None
        );
        assert_eq!(
            restored_search_path("C:", Path::new(r"C:\File.txt")),
            Some(r"C:\File.txt".into())
        );
    }
}
