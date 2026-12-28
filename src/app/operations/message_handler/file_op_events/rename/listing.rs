use super::super::super::watcher_reload::same_reload_folder;
use super::super::{completion_matches_panel, tab_listing_path, FileOperationResult};
use super::{apply_to_entry, FileEntry, ImageViewerApp, Rename};
use crate::app::file_operation_state::BatchRenameProgress;
use crate::domain::file_entry::is_archive_extension;
use crate::domain::special_paths::{is_search_view_path, is_virtual_path};
use crate::infrastructure::windows::directory_entry_filter::should_include_directory_entry;
use crate::ui::cache::FxHashSet;
use eframe::egui;
use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(test)]
mod parent_tests;
mod reveal;
#[cfg(test)]
mod tests;

pub(in super::super) fn matches_folder(view: &str, parent: &Path) -> bool {
    !view.is_empty() && !is_virtual_path(view) && completion_matches_panel(view, parent)
}

fn same_parent(item: &Path, folder: &Path) -> bool {
    item.parent()
        .is_some_and(|parent| same_reload_folder(folder, parent))
}

pub(in super::super) fn ends_batch(
    event: &FileOperationResult,
    operations: usize,
    progress: Option<&BatchRenameProgress>,
) -> bool {
    match event {
        FileOperationResult::RenameBatchCompleted { .. } => true,
        // A failed cycle may restore a parked item without a batch completion.
        // Ignore unrelated finishes while the worker still has steps to run.
        FileOperationResult::FinishedNoRefresh => {
            operations <= 1 || progress.is_some_and(|p| p.completed >= p.total)
        }
        FileOperationResult::Finished
        | FileOperationResult::ShellTransferReturned { .. }
        | FileOperationResult::OrganizerOperationRecovered { .. } => operations <= 1,
        _ => false,
    }
}

fn included(name: &str) -> bool {
    // Only the name changed. Leave attribute checks to the folder worker.
    should_include_directory_entry(name, 0, true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Rename,
    Exclude,
    Rediscover,
    Revalidate,
}

impl Change {
    fn needs_reload(self, loading: bool, pending_clear: bool, failed: bool) -> bool {
        self != Self::Rename || loading || pending_clear || failed
    }
}

fn classify(old: &Path, name: &str) -> Change {
    if !included(name) {
        return Change::Exclude;
    }
    // is_dir also represents navigable archives. Only enumeration can
    // distinguish a real directory from an archive and recover the file size.
    match old.file_name().and_then(|n| n.to_str()) {
        Some(old) if included(old) && is_archive_extension(old) == is_archive_extension(name) => {
            Change::Rename
        }
        _ => Change::Rediscover,
    }
}

impl Rename<'_> {
    fn panel_change(&self, view: &str, in_parent: bool, sender: bool) -> Change {
        if !in_parent {
            return Change::Rename;
        }
        // A folded parent match can identify a case-sensitive sibling. Only
        // the original sender can vouch for a worker-canonicalized spelling.
        if !sender && !same_parent(self.old, Path::new(view)) {
            return Change::Revalidate;
        }
        classify(self.old, self.name)
    }

    // A search owns its row updates, including filtered misses, but never
    // qualifies as the physical parent for confirmation or a folder reload.
    pub(in super::super) fn for_panel<'a>(
        &'a self,
        view: &str,
        in_parent: bool,
        search: &'a OnceCell<Self>,
    ) -> Option<&'a Self> {
        if in_parent {
            Some(self)
        } else if is_search_view_path(view) {
            Some(search.get_or_init(|| self.for_search()))
        } else {
            None
        }
    }

    fn update_selection(
        &self,
        selected: &mut Option<FileEntry>,
        multi: &mut FxHashSet<PathBuf>,
        target: Option<&Path>,
    ) -> bool {
        let focused = if let Some(item) = selected.as_mut().filter(|item| self.matches(&item.path))
        {
            if let Some(target) = target {
                apply_to_entry(item, target, self.name);
            } else {
                *selected = None;
            }
            true
        } else {
            false
        };
        if let Some(target) = target {
            if multi.remove(self.old)
                || multi.extract_if(|path| self.matches(path)).next().is_some()
            {
                multi.insert(target.to_owned());
            }
        } else {
            multi.retain(|path| !self.matches(path));
        }
        focused
    }

    fn update_rows(
        &self,
        all: &mut Arc<Vec<FileEntry>>,
        visible: &mut Arc<Vec<FileEntry>>,
        revision: &mut u64,
        target: Option<&Path>,
    ) -> Option<usize> {
        let shared = Arc::ptr_eq(all, visible);
        if shared {
            // Drop our second reference before make_mut, otherwise a batch
            // would clone every row for every single rename.
            *visible = Arc::default();
        }
        let source = self.apply_to_listing(all, target);
        // During a soft reload the visible snapshot can still contain a
        // renamed row that hasn't arrived in the new stream yet.
        let index = if shared {
            *visible = all.clone();
            source
        } else {
            self.apply_to_listing(visible, target)
        };
        if source.is_some() || index.is_some() {
            *revision = revision.wrapping_add(1);
        }
        index
    }
}

fn after_removal(index: Option<usize>, removed: usize) -> Option<usize> {
    index
        .filter(|&i| i != removed)
        .map(|i| if i > removed { i - 1 } else { i })
}

// The result drain can span frames. Generations follow focus swaps and a
// subsequent navigation supersedes the pending reload automatically.
fn reload_id() -> egui::Id {
    egui::Id::new("rename_folder_reloads")
}

fn defer_reload(ctx: &egui::Context, generation: usize, retire: impl FnOnce() -> usize) {
    ctx.data_mut(|data| {
        let pending = data.get_temp_mut_or_default::<Vec<usize>>(reload_id());
        if !pending.contains(&generation) {
            pending.push(retire());
        }
    });
}

fn take_reloads(ctx: &egui::Context, active: usize, inactive: Option<usize>) -> (bool, bool) {
    let pending = ctx
        .data_mut(|data| data.remove_temp::<Vec<usize>>(reload_id()))
        .unwrap_or_default();
    (
        pending.contains(&active),
        inactive.is_some_and(|id| pending.contains(&id)),
    )
}

impl ImageViewerApp {
    pub(in super::super) fn flush_rename_reloads(&mut self) {
        if self.file_operation_state.file_ops_in_progress == 0 {
            reveal::finish_operations(&self.ui_ctx, &self.tab_manager.tabs);
        }
        let other = self
            .dual_panel_inactive_state
            .as_ref()
            .filter(|panel| self.dual_panel_enabled && !is_virtual_path(&panel.path));
        let (active, inactive) =
            take_reloads(&self.ui_ctx, self.generation, other.map(|p| p.generation));
        let active = active && !is_virtual_path(&self.navigation_state.current_path);
        // Each job observes its own listing key. Invalidate both spellings
        // before either worker starts, or the second can revoke the first.
        if active {
            self.invalidate_listing_storage(
                &tab_listing_path(&self.navigation_state.current_path),
                false,
            );
        }
        if let Some(panel) = other.filter(|_| inactive) {
            let folder = tab_listing_path(&panel.path);
            if !self.directory_dirty_registry.is_dirty(&folder) {
                self.invalidate_listing_storage(&folder, false);
            }
        }
        if active {
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }
        if inactive {
            self.with_inactive_panel(Self::reload_folder_for_inactive);
        }
    }

    fn discard_filtered_rename_targets(&mut self, rename: &Rename<'_>, target: &Path) {
        let destination = Rename::new(target, rename.name);
        let affected = |path: &Path| rename.matches(path) || destination.matches(path);
        if !self.in_inactive_panel_context
            && self.pending_select_path.as_deref().is_some_and(affected)
        {
            self.pending_select_path = None;
        }
        if self.context_menu.origin.uses_file_view_location() {
            let menu = &self.context_menu;
            let left = self.dual_panel_active == crate::app::dual_panel::ActivePanel::Left;
            let local = menu.origin_panel_is_left.unwrap_or(left)
                == (left ^ self.in_inactive_panel_context);
            let indexed = local
                && menu
                    .item_index
                    .and_then(|i| self.items.get(i))
                    .is_some_and(|item| affected(&item.path));
            if indexed || menu.target_paths.iter().any(|path| affected(path)) {
                self.context_menu.close();
                self.invalidate_context_menu_workers();
            }
        }
        if self
            .renaming_state
            .as_ref()
            .is_some_and(|(path, _)| affected(path))
        {
            self.renaming_state = None;
            self.focus_rename = false;
        }
        self.rectangle_selection_state = None;
    }

    fn defer_rename_reload(&mut self) {
        defer_reload(&self.ui_ctx.clone(), self.generation, || {
            self.bump_folder_load_generation();
            self.invalidate_active_items_rebuild();
            self.generation
        });
        // Keep the visible snapshot until the coalesced replacement arrives.
        self.is_loading_folder = true;
        self.loading_started_at = std::time::Instant::now();
        self.hold_visible_items_until_load_complete = true;
    }

    pub(in super::super) fn apply_rename_to_panel(
        &mut self,
        rename: &Rename<'_>,
        new: &Path,
        in_parent: bool,
        sender: bool,
    ) -> bool {
        let change = rename.panel_change(&self.navigation_state.current_path, in_parent, sender);
        if change == Change::Revalidate {
            self.defer_rename_reload();
            return false;
        }
        let reload = in_parent
            && change.needs_reload(
                self.is_loading_folder,
                self.pending_all_items_clear,
                self.folder_load_error.is_some(),
            );
        let local_target = in_parent
            .then(|| tab_listing_path(&self.navigation_state.current_path).join(rename.name));
        let target = local_target.as_deref().unwrap_or(new);
        let focused = rename.update_selection(
            &mut self.selected_file,
            &mut self.multi_selection,
            (change != Change::Exclude).then_some(target),
        );
        if change == Change::Exclude {
            self.discard_filtered_rename_targets(rename, target);
            if focused {
                self.selected_item = None;
                self.selected_thumbnail = None;
                self.selected_metadata = None;
                self.selected_gif = None;
                self.scroll_to_selected = false;
            }
        } else if in_parent
            && !self.in_inactive_panel_context
            && self
                .pending_select_path
                .as_deref()
                .is_some_and(|path| rename.matches(path))
        {
            // A pending single selection would replace the whole batch selection.
            self.pending_select_path = (self.multi_selection.len() <= 1).then(|| target.to_owned());
        }

        let revision = self.items_revision;
        let replacement = (change == Change::Rename).then_some(target);
        let visible = rename.update_rows(
            &mut self.all_items,
            &mut self.items,
            &mut self.items_revision,
            replacement,
        );
        if let Some(index) = visible.filter(|_| replacement.is_none()) {
            self.total_items = self.items.len();
            self.selected_item = after_removal(self.selected_item, index);
            self.selection_anchor = after_removal(self.selection_anchor, index);
            self.rebuild_group_projection();
        }

        if reload {
            self.defer_rename_reload();
        } else if self.items_revision != revision {
            self.invalidate_and_schedule_items_rebuild();
            if focused && visible.is_some() {
                self.selected_item = visible;
            }
        }
        true
    }
}
