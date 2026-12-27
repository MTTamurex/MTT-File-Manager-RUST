//! Check cross-panel results without copying the inactive directory listing.
use crate::app::dual_panel::PanelSnapshot;
use crate::app::state::visible_items_for_snapshot;
use crate::domain::file_entry::FileEntry;
use rustc_hash::FxHashSet;
use std::path::Path;

/// Borrow only for the duration of a worker drain. Usually every result is for
/// a visible item. For prefetch and late results, index the filtered listing
/// incrementally, visiting each additional item at most once.
#[derive(Default)]
pub(super) struct InactivePaths<'a> {
    panel: Option<&'a PanelSnapshot>,
    paths: FxHashSet<&'a Path>,
    before: &'a [FileEntry],
    after: &'a [FileEntry],
}

impl<'a> InactivePaths<'a> {
    pub(super) fn new(enabled: bool, panel: Option<&'a PanelSnapshot>) -> Self {
        Self {
            panel: panel.filter(|_| enabled),
            ..Default::default()
        }
    }

    pub(super) fn is_current(&self, generation: usize) -> bool {
        generation != 0
            && self
                .panel
                .is_some_and(|panel| panel.generation == generation)
    }

    fn index_visible(&mut self, panel: &'a PanelSnapshot) {
        let items = visible_items_for_snapshot(panel);
        self.after = items;
        if let Some(selected) = &panel.selected_file {
            self.add(selected);
        }
        if crate::application::grouping::is_grouping_rendered(
            panel.view_mode,
            &panel.group_projection,
        ) {
            for &(position, _) in &panel.visible_group_paths {
                if let Some(item) = items.get(position) {
                    self.add(item);
                }
            }
        } else if let Some((first, last)) = panel.visible_index_range {
            let end = last.saturating_add(1).min(items.len());
            if let Some(visible) = items.get(first..end) {
                self.before = &items[..first];
                self.after = &items[end..];
                for item in visible {
                    self.add(item);
                }
            }
        }
    }

    fn add(&mut self, item: &'a FileEntry) {
        self.paths.insert(&item.path);
        if let Some(cover) = item.folder_cover.as_deref() {
            self.paths.insert(cover);
        }
    }

    pub(super) fn contains(&mut self, path: &Path) -> bool {
        if self.paths.is_empty() {
            let Some(panel) = self.panel else {
                return false;
            };
            self.index_visible(panel);
        }
        if self.paths.contains(path) {
            return true;
        }
        // Prefetch is usually within a few rows of either viewport edge.
        // Expand outwards so scrolling deep into a folder stays inexpensive.
        while !self.before.is_empty() || !self.after.is_empty() {
            if let Some((item, rest)) = self.before.split_last() {
                self.before = rest;
                self.add(item);
            }
            if let Some((item, rest)) = self.after.split_first() {
                self.after = rest;
                self.add(item);
            }
            if self.paths.contains(path) {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_prefetch_near_the_end_does_not_index_the_directory_prefix() {
        let items = (0..100)
            .map(|i| FileEntry::from_path(format!("image-{i}.jpg").into(), false))
            .collect();
        let mut panel = crate::tabs::test_panel_snapshot("C:\\");
        panel.items = std::sync::Arc::new(items);
        panel.visible_index_range = Some((90, 94));
        let mut paths = InactivePaths::new(true, Some(&panel));
        for i in [95, 89, 94] {
            assert!(paths.contains(&panel.items[i].path));
        }
        assert_eq!(paths.paths.len(), 7);
        assert!(paths.contains(&panel.items[0].path));
        assert!(!paths.contains(Path::new("absent.jpg")));
        assert_eq!(paths.paths.len(), 100);
    }

    #[test]
    fn visible_results_do_not_require_indexing_every_item() {
        let items = ["a.jpg", "b.jpg", "c.jpg", "d.jpg"]
            .map(|path| FileEntry::from_path(path.into(), false));
        let mut selected = FileEntry::from_path("folder".into(), true);
        selected.folder_cover = Some("folder/cover.jpg".into());
        let mut panel = crate::tabs::test_panel_snapshot("C:\\");
        panel.generation = 7;
        panel.items_snapshot_compact = true;
        panel.all_items = std::sync::Arc::new(Vec::from(items));
        panel.visible_index_range = Some((3, 3));
        panel.selected_file = Some(selected);
        let mut paths = InactivePaths::new(true, Some(&panel));
        assert!(paths.is_current(7));
        assert!(!paths.is_current(0));
        for path in ["folder", "folder/cover.jpg", "d.jpg"] {
            assert!(paths.contains(Path::new(path)));
        }
        assert_eq!(paths.before.len(), 3);
        assert!(paths.after.is_empty());
        assert!(paths.contains(Path::new("b.jpg")));
        assert_eq!(paths.before.len(), 1);
        assert!(paths.contains(Path::new("a.jpg")));
        assert!(paths.before.is_empty());
        assert!(!paths.contains(Path::new("filtered.jpg")));
        assert!(paths.is_current(7));
        assert!(!InactivePaths::new(false, Some(&panel)).is_current(7));
        assert!(paths.contains(Path::new("c.jpg")));
        assert!(!InactivePaths::new(true, None).contains(Path::new("d.jpg")));
    }
}
