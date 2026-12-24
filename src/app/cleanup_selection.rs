//! Cleanup review selection
//!
//! Each category has a contiguous range of candidates. Sorting changes only
//! the display order; selection, keyboard focus and deletion keep using the
//! original indices. Totals are updated on each change, never per frame.

mod order;
pub(crate) use order::{CleanupColumn, CleanupSort};

use crate::domain::cleanup::{CleanupCandidate, CleanupCategoryId};
use std::cmp::Reverse;
use std::ops::Range;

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
    pub(crate) sort: CleanupSort,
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
    display_order: Vec<usize>,
    selected: Vec<bool>,
    groups: Vec<CategoryGroup>,
    selected_count: usize,
    selected_bytes: u64,
}

impl CleanupSelection {
    /// Sorts candidates by category and size, then applies each category's
    /// initial selection. Opt-in items still contribute to the available size.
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
                    sort: CleanupSort::default(),
                }),
            }
        }
        let mut selected = vec![false; candidates.len()];
        for group in &mut groups {
            if group.category.selected_by_default() {
                selected[group.range.clone()].fill(true);
                group.selected_count = group.item_count();
                group.selected_bytes = group.total_bytes;
            }
        }
        Self {
            selected,
            selected_count: groups.iter().map(|group| group.selected_count).sum(),
            selected_bytes: groups.iter().map(|group| group.selected_bytes).sum(),
            display_order: (0..candidates.len()).collect(),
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

    /// Carry the reviewed metadata through to the deletion worker.
    pub fn selected_items(&self) -> Vec<CleanupCandidate> {
        self.candidates
            .iter()
            .zip(&self.selected)
            .filter(|(_, selected)| **selected)
            .map(|(candidate, _)| candidate.clone())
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
    use crate::domain::cleanup::test_candidate as candidate;
    use std::path::PathBuf;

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
    fn columns_toggle_natural_names_numeric_sizes_and_dates_without_moving_selection() {
        use CleanupCategoryId::{CrashDumps, UserTemp};
        use CleanupColumn::{Modified, Name, Size};
        let mut selection = CleanupSelection::new(
            [
                ("other.tmp", UserTemp, 1, 0),
                ("file10.dmp", CrashDumps, 100, 30),
                ("File2.dmp", CrashDumps, 9, 100),
                ("file1.dmp", CrashDumps, 20, 2),
            ]
            .into_iter()
            .map(|(name, category, size, modified_unix)| CleanupCandidate {
                modified_unix,
                metadata_stamp: size + 1,
                ..candidate(name, category, size)
            })
            .collect(),
        );
        selection.set_selected(2, false);
        let displayed = |items: &CleanupSelection| {
            [0, 1, 2, 3].map(|row| items.candidates()[items.candidate_index(row)].size)
        };
        assert_eq!(displayed(&selection), [1, 100, 20, 9]);
        for (column, expected) in [
            (Size, [1, 9, 20, 100]),
            (Size, [1, 100, 20, 9]),
            (Name, [1, 20, 9, 100]),
            (Name, [1, 100, 9, 20]),
            (Modified, [1, 9, 100, 20]),
            (Modified, [1, 20, 100, 9]),
        ] {
            selection.sort_category(CrashDumps, column);
            assert_eq!(displayed(&selection), expected);
            assert_eq!(selection.groups()[0].sort, CleanupSort::default());
            assert_eq!(selection.selected_bytes(), 110);
            assert_eq!(
                selection
                    .selected_items()
                    .iter()
                    .map(|c| c.metadata_stamp)
                    .collect::<Vec<_>>(),
                [2, 101, 10]
            );
        }
        let first = selection.candidate_index(1);
        assert!(!selection.is_selected(first));
        selection.set_selected(first, true);
        assert_eq!(selection.selected_bytes(), 130);
        assert_eq!(selection.groups()[1].selection(), CategorySelection::All);
    }

    #[test]
    fn duplicate_names_use_their_paths_and_a_new_scan_restores_the_default_order() {
        use CleanupCategoryId::DevelopmentCaches;
        let items = vec![
            candidate(r"b\file.bin", DevelopmentCaches, 3),
            candidate(r"a\file.bin", DevelopmentCaches, 1),
        ];
        let mut selection = CleanupSelection::new(items.clone());
        selection.sort_category(DevelopmentCaches, CleanupColumn::Name);
        assert_eq!(selection.candidate_index(0), 1);
        selection.set_selected(1, true);
        selection.sort_category(DevelopmentCaches, CleanupColumn::Name);
        assert_eq!(selection.candidate_index(0), 1);
        assert_eq!(selection.selected_items()[0].path, items[1].path);
        let fresh = CleanupSelection::new(items);
        assert_eq!(fresh.candidate_index(0), 0);
        assert_eq!(fresh.groups()[0].sort, CleanupSort::default());
        assert_eq!(fresh.selected_count(), 0);
    }

    #[test]
    fn original_categories_start_selected() {
        let selection = sample();
        assert_eq!(selection.selected_count(), 3);
        assert_eq!(selection.selected_bytes(), 111);
        assert!(selection
            .groups()
            .iter()
            .all(|group| group.selection() == CategorySelection::All));
    }

    #[test]
    fn new_categories_require_selection_and_keep_their_available_totals() {
        use CleanupCategoryId::*;
        let mut selection = CleanupSelection::new(
            CleanupCategoryId::ALL
                .iter()
                .enumerate()
                .map(|(index, &id)| candidate(format!("file{index}.tmp"), id, 10))
                .collect(),
        );
        assert_eq!(selection.groups().len(), 10);
        assert_eq!(selection.selected_count(), 6);
        assert_eq!(selection.selected_bytes(), 60);
        for id in [
            DevelopmentCaches,
            GpuShaderCache,
            UserErrorReports,
            WindowsMinidumps,
        ] {
            let group = selection
                .groups()
                .iter()
                .find(|g| g.category == id)
                .unwrap();
            assert_eq!((group.item_count(), group.total_bytes), (1, 10));
            assert_eq!(group.selection(), CategorySelection::None);
            assert!(!selection.is_selected(group.range.start));
            selection.set_category_selected(id, true);
        }
        assert_eq!(selection.selected_items().len(), 10);
        assert_eq!(selection.selected_bytes(), 100);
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
            selection
                .selected_items()
                .into_iter()
                .map(|item| (item.path, item.size))
                .collect::<Vec<_>>(),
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
