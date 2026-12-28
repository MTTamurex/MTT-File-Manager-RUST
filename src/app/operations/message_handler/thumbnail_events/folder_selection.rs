use super::super::{
    dual_panel_events::folder_key_for_match, panel_tab_cache::is_filesystem_panel_path,
};
use super::{FileEntry, ImageViewerApp};
use crate::domain::file_entry::{is_archive_extension, ViewMode};
use crate::domain::file_tag::normalize_tag_path_key;
use crate::ui::views::rectangle_selection::RectangleSelectionSource;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn entry_key(path: &Path) -> PathBuf {
    PathBuf::from(normalize_tag_path_key(path))
}

fn exact_leaf_key(path: &Path) -> PathBuf {
    let mut key = entry_key(path);
    if let Some(name) = path.file_name() {
        key.set_file_name(name);
    }
    key
}

fn unique_aliases<'a, 'b>(
    all_items: &'a [FileEntry],
    unmatched: impl Iterator<Item = &'b Path>,
    key: fn(&Path) -> PathBuf,
) -> FxHashMap<PathBuf, Option<&'a Path>> {
    let mut aliases: FxHashMap<_, Option<&Path>> =
        unmatched.map(|path| (key(path), None)).collect();
    for item in all_items {
        if aliases.is_empty() {
            break;
        }
        // Scan through the last row: two distinct paths can fold to the same
        // key in a case-sensitive directory. Never reinsert a rejected key.
        if let Entry::Occupied(mut candidate) = aliases.entry(key(item.path())) {
            if candidate.get().is_some_and(|path| path != item.path()) {
                candidate.remove();
            } else {
                candidate.insert(Some(item.path()));
            }
        }
    }
    aliases
}

// A unique result can be the last of two case-sensitive siblings. Compare
// leaf names within each previous snapshot, ignoring aliases of the parent.
fn mark_siblings<'a, 'b>(
    previous: impl Iterator<Item = &'b Path>,
    aliases: &FxHashMap<PathBuf, Option<&'a Path>>,
    siblings: &mut FxHashSet<&'a Path>,
) {
    let mut names = FxHashMap::default();
    for path in previous {
        let Some(&Some(listed)) = aliases.get(&entry_key(path)) else {
            continue;
        };
        let name = path.file_name();
        if *names.entry(listed).or_insert(name) != name {
            siblings.insert(listed);
        }
    }
}

#[derive(Default)]
struct SelectionChanges<'a> {
    replacements: FxHashMap<PathBuf, &'a Path>,
    selection_changed: bool,
    clear_focus: bool,
}

// Ctrl-click can leave focus outside the selection. Check it independently
// without adding it to the paths that commands will use.
fn reconcile_paths<'a>(
    view: &str,
    mode: ViewMode,
    all_items: &'a [FileEntry],
    visible: &[FileEntry],
    selection: &mut FxHashSet<PathBuf>,
    focus: Option<&Path>,
) -> SelectionChanges<'a> {
    let mut changes = SelectionChanges::default();
    let count = selection.len();
    let miller = (mode == ViewMode::Miller).then(|| folder_key_for_match(Path::new(view)));
    let in_ancestor = |path: &Path| {
        miller.as_deref().is_some_and(|current| {
            entry_key(path)
                .parent()
                .is_some_and(|parent| current != parent && current.starts_with(parent))
        })
    };
    if all_items.is_empty() {
        selection.retain(|path| in_ancestor(path));
        changes.selection_changed = count != selection.len();
        changes.clear_focus = focus.map_or(selection.is_empty(), |path| !in_ancestor(path));
        return changes;
    }

    // Borrow only the requested rows. Path equality takes priority over any
    // case-folded alias, but can itself hide differences in separators.
    let wanted = count + usize::from(focus.is_some_and(|path| !selection.contains(path)));
    let mut exact = FxHashSet::with_capacity_and_hasher(wanted, Default::default());
    for item in all_items {
        if exact.len() == wanted {
            break;
        }
        if selection.contains(&item.path) || focus == Some(item.path()) {
            exact.insert(item.path());
        }
    }

    let selected = selection.iter().map(PathBuf::as_path).chain(focus);
    let mut unmatched = selected
        .clone()
        .filter(|path| !exact.contains(*path) && !in_ancestor(path));
    let aliases = unique_aliases(all_items, unmatched.clone(), entry_key);
    // Missing rows keep a None slot. Only collisions lost their key: retry
    // those with the original leaf so siblings can share a parent alias.
    let collisions = unmatched
        .clone()
        .filter(|path| !aliases.contains_key(&entry_key(path)));
    let by_leaf = unique_aliases(all_items, collisions, exact_leaf_key);
    let alias_for = |path: &Path| {
        aliases
            .get(&entry_key(path))
            .or_else(|| by_leaf.get(&exact_leaf_key(path)))
            .copied()
            .flatten()
    };
    let mut siblings = FxHashSet::default();
    if !aliases.is_empty()
        && unmatched.any(|old| alias_for(old).is_some_and(|new| old.file_name() != new.file_name()))
    {
        mark_siblings(visible.iter().map(FileEntry::path), &aliases, &mut siblings);
        mark_siblings(selected, &aliases, &mut siblings);
    }
    let mut keep = |path: &Path| {
        let matched = exact.get(path).copied();
        if matched.is_some_and(|listed| path.as_os_str() == listed.as_os_str()) || in_ancestor(path)
        {
            return true;
        }
        let Some(listed) = matched.or_else(|| alias_for(path)) else {
            return false;
        };
        if siblings.contains(listed) && path.file_name() != listed.file_name() {
            return false;
        }
        changes.replacements.insert(path.to_path_buf(), listed);
        true
    };
    selection.retain(|path| keep(path));
    changes.clear_focus = focus.is_some_and(|path| !keep(path));
    changes.selection_changed = count != selection.len();
    for (old, listed) in &changes.replacements {
        if selection.remove(old) {
            selection.insert(listed.to_path_buf());
            changes.selection_changed = true;
        }
    }
    changes
}

// Until sorting finishes, commands and tab restoration still read `items`.
// A filtered path may have no visible row, so check before detaching the Arc.
fn rebind_visible_paths(
    items: &mut Arc<Vec<FileEntry>>,
    replacements: &FxHashMap<PathBuf, &Path>,
) -> bool {
    let replacement = |item: &FileEntry| {
        replacements
            .get(&item.path)
            .copied()
            .filter(|path| path.as_os_str() != item.path.as_os_str())
    };
    let Some(first) = items.iter().position(|item| replacement(item).is_some()) else {
        return false;
    };
    for item in &mut Arc::make_mut(items)[first..] {
        if let Some(path) = replacement(item) {
            item.path = path.to_path_buf();
        }
    }
    true
}

// Only fields exchanged by PanelSnapshot::swap_with_app. The previous visible
// rows can still supply a command's fallback index until the final sort lands.
macro_rules! reconcile_panel {
    ($panel:ident, $view:expr) => {{
        let changes = if !$panel.is_loading_folder
            && !$panel.pending_all_items_clear
            && $panel.folder_load_error.is_none()
            && is_filesystem_panel_path($view)
            && !is_archive_extension($view)
        {
            let focus = $panel
                .selected_file
                .as_ref()
                .or_else(|| $panel.selected_item.and_then(|i| $panel.items.get(i)));
            reconcile_paths(
                $view,
                $panel.view_mode,
                &$panel.all_items,
                &$panel.items,
                &mut $panel.multi_selection,
                focus.map(FileEntry::path),
            )
        } else {
            SelectionChanges::default()
        };
        if !changes.replacements.is_empty() {
            if let Some(file) = $panel.selected_file.as_mut() {
                if let Some(path) = changes.replacements.get(&file.path) {
                    // Preview refresh still needs the old size and timestamps.
                    file.path = path.to_path_buf();
                }
            }
            if rebind_visible_paths(&mut $panel.items, &changes.replacements) {
                $panel.items_revision = $panel.items_revision.wrapping_add(1);
            }
        }
        if (changes.clear_focus || changes.selection_changed)
            && $panel
                .rectangle_selection_state
                .as_ref()
                .is_some_and(|state| state.source == RectangleSelectionSource::CurrentItems)
        {
            $panel.rectangle_selection_state = None;
        }
        if changes.clear_focus {
            $panel.selected_item = None;
            $panel.selected_file = None;
            $panel.selection_anchor = None;
            $panel.scroll_to_selected = false;
            $panel.selected_thumbnail = None;
            $panel.selected_metadata = None;
            $panel.selected_gif = None;
        }
        changes.clear_focus
    }};
}

impl ImageViewerApp {
    pub(in super::super) fn reconcile_completed_folder_selection(&mut self) {
        let nav = &self.navigation_state;
        if nav.is_computer_view || nav.is_recycle_bin_view {
            return;
        }
        let had_focus = self.selected_file.is_some();
        if reconcile_panel!(self, &nav.current_path) && !self.in_inactive_panel_context {
            self.scroll_request = crate::app::state::ScrollRequest::None;
            self.last_metadata_request = None;
            self.defer_preview_work_after_selection = false;
            if had_focus {
                // The GIF cache is shared with the other pane.
                self.close_embedded_preview_for_selection_change();
                self.update_video_visibility();
            }
        }
    }
}

#[cfg(test)]
mod tests;
