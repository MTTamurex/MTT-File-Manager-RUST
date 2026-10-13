//! Cleanup review selection
//!
//! Holds the scanned candidates sorted by category and size (largest first),
//! so every category is one contiguous range, plus the per-item selection
//! and per-category totals. Totals are updated on each change instead of
//! being recomputed per frame, keeping the review list cheap with thousands
//! of items.

use crate::domain::cleanup::{CleanupCandidate, CleanupCategoryId};
use std::cmp::Reverse;
use std::ops::Range;
use std::path::PathBuf;

/// How much of a category is selected (drives its tri-state checkbox).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CategorySelection {
    All,
    Partial,
    None,
}

/// One category's slice of the candidates and its totals.
#[derive(Clone, Debug)]
pub struct CategoryGroup {
    pub category: CleanupCategoryId,
    /// Candidate indices of this category.
    pub range: Range<usize>,
    pub total_bytes: u64,
    pub selected_count: usize,
    pub selected_bytes: u64,
}

impl CategoryGroup {
    pub fn item_count(&self) -> usize {
        self.range.len()
    }

    pub fn selection(&self) -> CategorySelection {
        match self.selected_count {
            0 => CategorySelection::None,
            count if count == self.item_count() => CategorySelection::All,
            _ => CategorySelection::Partial,
        }
    }
}

#[derive(Default)]
pub struct CleanupSelection {
    candidates: Vec<CleanupCandidate>,
    selected: Vec<bool>,
    groups: Vec<CategoryGroup>,
    selected_count: usize,
    selected_bytes: u64,
}

impl CleanupSelection {
    /// Sorts the candidates (category order, then largest first) and selects
    /// everything.
    pub fn new(mut candidates: Vec<CleanupCandidate>) -> Self {
        candidates.sort_by(|a, b| {
            (a.category_id, Reverse(a.size), &a.path).cmp(&(
                b.category_id,
                Reverse(b.size),
                &b.path,
            ))
        });
        let mut groups: Vec<CategoryGroup> = Vec::new();
        for (index, candidate) in candidates.iter().enumerate() {
            match groups.last_mut() {
                Some(group) if group.category == candidate.category_id => {
                    group.range.end = index + 1;
                    group.total_bytes += candidate.size;
                }
                _ => groups.push(CategoryGroup {
                    category: candidate.category_id,
                    range: index..index + 1,
                    total_bytes: candidate.size,
                    selected_count: 0,
                    selected_bytes: 0,
                }),
            }
        }
        for group in &mut groups {
            group.selected_count = group.item_count();
            group.selected_bytes = group.total_bytes;
        }
        Self {
            selected: vec![true; candidates.len()],
            selected_count: candidates.len(),
            selected_bytes: groups.iter().map(|group| group.total_bytes).sum(),
            candidates,
            groups,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.candidates.is_empty()
    }

    pub fn candidates(&self) -> &[CleanupCandidate] {
        &self.candidates
    }

    pub fn groups(&self) -> &[CategoryGroup] {
        &self.groups
    }

    pub fn is_selected(&self, index: usize) -> bool {
        self.selected.get(index).copied().unwrap_or(false)
    }

    pub fn selected_count(&self) -> usize {
        self.selected_count
    }

    pub fn selected_bytes(&self) -> u64 {
        self.selected_bytes
    }

    /// (path, scan size) of the selected candidates, in list order.
    pub fn selected_items(&self) -> Vec<(PathBuf, u64)> {
        self.candidates
            .iter()
            .zip(&self.selected)
            .filter(|(_, selected)| **selected)
            .map(|(candidate, _)| (candidate.path.clone(), candidate.size))
            .collect()
    }

    pub fn set_selected(&mut self, index: usize, selected: bool) {
        let Some(current) = self.selected.get(index).copied() else {
            return;
        };
        if current == selected {
            return;
        }
        self.selected[index] = selected;
        let size = self.candidates[index].size;
        let Some(group) = self
            .groups
            .iter_mut()
            .find(|group| group.range.contains(&index))
        else {
            return;
        };
        if selected {
            group.selected_count += 1;
            group.selected_bytes += size;
            self.selected_count += 1;
            self.selected_bytes += size;
        } else {
            group.selected_count -= 1;
            group.selected_bytes -= size;
            self.selected_count -= 1;
            self.selected_bytes -= size;
        }
    }

    /// Selects or clears every candidate of one category.
    pub fn set_category_selected(&mut self, category: CleanupCategoryId, selected: bool) {
        let Some(range) = self
            .groups
            .iter()
            .find(|group| group.category == category)
            .map(|group| group.range.clone())
        else {
            return;
        };
        for index in range {
            self.set_selected(index, selected);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(path: &str, category: CleanupCategoryId, size: u64) -> CleanupCandidate {
        CleanupCandidate {
            path: PathBuf::from(path),
            category_id: category,
            size,
            is_dir: false,
            modified_unix: 0,
        }
    }

    fn sample() -> CleanupSelection {
        CleanupSelection::new(vec![
            candidate("small.tmp", CleanupCategoryId::UserTemp, 1),
            candidate("dump.dmp", CleanupCategoryId::CrashDumps, 100),
            candidate("big.tmp", CleanupCategoryId::UserTemp, 10),
        ])
    }

    #[test]
    fn candidates_are_grouped_by_category_and_sorted_largest_first() {
        let selection = sample();
        let names: Vec<_> = selection
            .candidates()
            .iter()
            .map(|candidate| candidate.path.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["big.tmp", "small.tmp", "dump.dmp"]);
        let groups = selection.groups();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].category, CleanupCategoryId::UserTemp);
        assert_eq!(groups[0].range, 0..2);
        assert_eq!(groups[0].total_bytes, 11);
        assert_eq!(groups[1].range, 2..3);
    }

    #[test]
    fn everything_starts_selected() {
        let selection = sample();
        assert_eq!(selection.selected_count(), 3);
        assert_eq!(selection.selected_bytes(), 111);
        assert!(selection
            .groups()
            .iter()
            .all(|group| group.selection() == CategorySelection::All));
    }

    #[test]
    fn item_toggles_update_category_and_totals() {
        let mut selection = sample();
        selection.set_selected(0, false);
        selection.set_selected(0, false); // idempotent
        assert_eq!(selection.selected_count(), 2);
        assert_eq!(selection.selected_bytes(), 101);
        let group = &selection.groups()[0];
        assert_eq!(group.selection(), CategorySelection::Partial);
        assert_eq!((group.selected_count, group.selected_bytes), (1, 1));
        assert_eq!(
            selection.selected_items(),
            vec![
                (PathBuf::from("small.tmp"), 1),
                (PathBuf::from("dump.dmp"), 100)
            ]
        );
    }

    #[test]
    fn category_toggle_affects_only_that_category() {
        let mut selection = sample();
        selection.set_category_selected(CleanupCategoryId::UserTemp, false);
        assert_eq!(selection.groups()[0].selection(), CategorySelection::None);
        assert_eq!(selection.groups()[1].selection(), CategorySelection::All);
        assert_eq!(selection.selected_count(), 1);
        selection.set_category_selected(CleanupCategoryId::UserTemp, true);
        assert_eq!(selection.selected_count(), 3);
        // Unknown category / index are ignored.
        selection.set_category_selected(CleanupCategoryId::SystemTemp, false);
        selection.set_selected(99, false);
        assert_eq!(selection.selected_count(), 3);
    }
}
