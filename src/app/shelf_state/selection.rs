//! Selecting shelf items, so an operation can take only some of them.

use super::{comparable_path, ShelfScope, ShelfState};
use std::path::{Path, PathBuf};

impl ShelfState {
    pub fn is_selected(&self, path: &Path) -> bool {
        self.selected.contains(&comparable_path(path))
    }

    pub fn selected_count(&self) -> usize {
        self.selected.len()
    }

    /// Selects the item at `index` as a click does: alone, toggled with
    /// `ctrl`, or as the range from the last clicked item with `shift`. A
    /// plain click on the only selected item clears the selection, so the
    /// operations take every item again.
    pub fn click(&mut self, index: usize, ctrl: bool, shift: bool) {
        let Some(key) = self
            .items
            .get(index)
            .map(|item| comparable_path(&item.path))
        else {
            return;
        };
        match (shift, self.anchor) {
            (true, Some(anchor)) => {
                if !ctrl {
                    self.selected.clear();
                }
                let (from, to) = (anchor.min(index), anchor.max(index));
                self.selected.extend(
                    self.items[from..=to.min(self.items.len() - 1)]
                        .iter()
                        .map(|item| comparable_path(&item.path)),
                );
                return;
            }
            _ if ctrl => {
                if !self.selected.remove(&key) {
                    self.selected.insert(key);
                }
            }
            _ if self.selected.len() == 1 && self.selected.contains(&key) => {
                self.selected.clear();
            }
            _ => {
                self.selected.clear();
                self.selected.insert(key);
            }
        }
        self.anchor = Some(index);
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    /// What an operation takes: the selected items, or all of them when
    /// nothing is selected. In shelf order.
    pub fn targets(&self) -> Vec<PathBuf> {
        self.targets_for(ShelfScope::SelectionOrAll)
    }

    pub(crate) fn targets_for(&self, scope: ShelfScope) -> Vec<PathBuf> {
        let take_all = scope == ShelfScope::All || self.selected.is_empty();
        self.items
            .iter()
            .filter(|item| take_all || self.is_selected(&item.path))
            .map(|item| item.path.clone())
            .collect()
    }

    /// Takes the selected items off the shelf, or every item when nothing is
    /// selected. The files themselves are not touched.
    pub fn remove_targets(&mut self) {
        if self.selected.is_empty() {
            self.clear();
        } else {
            let selected = std::mem::take(&mut self.selected);
            self.items
                .retain(|item| !selected.contains(&comparable_path(&item.path)));
            self.prune_selection();
        }
    }

    /// Forgets selected items that left the shelf.
    pub(super) fn prune_selection(&mut self) {
        let present: std::collections::HashSet<String> = self
            .items
            .iter()
            .map(|item| comparable_path(&item.path))
            .collect();
        self.selected.retain(|key| present.contains(key));
        // Removals shift the items after them: keep the anchor only while it
        // still marks a selected item.
        let anchored = self.anchor.and_then(|anchor| self.items.get(anchor));
        if !anchored.is_some_and(|item| self.selected.contains(&comparable_path(&item.path))) {
            self.anchor = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::app::shelf_state::{ShelfItem, ShelfScope, ShelfState};
    use std::path::PathBuf;

    fn shelf(names: &[&str]) -> ShelfState {
        let mut shelf = ShelfState::default();
        shelf.add(names.iter().map(|name| ShelfItem {
            path: PathBuf::from(r"C:\folder").join(name),
            is_dir: false,
            size: None,
        }));
        shelf
    }

    fn names(paths: Vec<PathBuf>) -> Vec<String> {
        paths
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn without_a_selection_operations_take_every_item() {
        assert_eq!(names(shelf(&["a", "b"]).targets()), ["a", "b"]);
    }

    #[test]
    fn taking_every_item_preserves_the_dock_selection() {
        let mut shelf = shelf(&["a", "b", "c"]);
        shelf.click(1, false, false);
        assert_eq!(names(shelf.targets_for(ShelfScope::All)), ["a", "b", "c"]);
        assert_eq!(names(shelf.targets()), ["b"]);
    }

    #[test]
    fn clicks_select_one_toggle_and_extend() {
        let mut shelf = shelf(&["a", "b", "c", "d"]);
        shelf.click(1, false, false);
        assert_eq!(names(shelf.targets()), ["b"]);
        shelf.click(3, false, true);
        assert_eq!(names(shelf.targets()), ["b", "c", "d"]);
        shelf.click(2, true, false);
        assert_eq!(names(shelf.targets()), ["b", "d"]);
        shelf.click(0, false, false);
        assert_eq!(names(shelf.targets()), ["a"]);
        // Clicking the only selected item again returns to every item.
        shelf.click(0, false, false);
        assert_eq!(shelf.selected_count(), 0);
        assert_eq!(names(shelf.targets()), ["a", "b", "c", "d"]);
    }

    #[test]
    fn removing_targets_takes_the_selection_or_everything() {
        let mut shelf = shelf(&["a", "b", "c"]);
        shelf.click(0, false, false);
        shelf.click(2, true, false);
        shelf.remove_targets();
        assert_eq!(names(shelf.targets()), ["b"]);
        assert_eq!(shelf.selected_count(), 0);
        shelf.remove_targets();
        assert!(shelf.is_empty());
    }

    #[test]
    fn a_removal_before_the_anchor_does_not_shift_the_range() {
        let mut shelf = shelf(&["a", "b", "c", "d"]);
        shelf.click(2, false, false);
        shelf.click(0, true, false);
        // "a" is removed; the anchor index 0 would now point at "b".
        shelf.remove(&PathBuf::from(r"C:\folder\a"));
        shelf.click(2, false, true);
        // Without a valid anchor, a shift-click selects only the item.
        assert_eq!(names(shelf.targets()), ["d"]);
    }

    #[test]
    fn items_leaving_the_shelf_leave_the_selection() {
        let mut shelf = shelf(&["a", "b"]);
        shelf.click(1, false, false);
        shelf.remove(&PathBuf::from(r"C:\folder\b"));
        assert_eq!(shelf.selected_count(), 0);
        assert_eq!(names(shelf.targets()), ["a"]);
    }
}
