//! Review ordering is local to a category and lasts until the next scan.

use super::{CleanupCandidate, CleanupCategoryId, CleanupSelection};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum CleanupColumn {
    Name,
    Size,
    Modified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CleanupSort {
    pub column: CleanupColumn,
    pub descending: bool,
}

impl Default for CleanupSort {
    fn default() -> Self {
        Self {
            column: CleanupColumn::Size,
            descending: true,
        }
    }
}

impl CleanupSort {
    pub fn next(self, column: CleanupColumn) -> Self {
        let descending = if self.column == column {
            !self.descending
        } else {
            column != CleanupColumn::Name
        };
        Self { column, descending }
    }

    fn compare(self, a: &CleanupCandidate, b: &CleanupCandidate) -> std::cmp::Ordering {
        let order = match self.column {
            CleanupColumn::Name => natord::compare_ignore_case(&a.file_name(), &b.file_name()),
            CleanupColumn::Size => a.size.cmp(&b.size),
            CleanupColumn::Modified => a.modified_unix.cmp(&b.modified_unix),
        };
        let order = if self.descending {
            order.reverse()
        } else {
            order
        };
        // Several cache roots can contain the same display name.
        order.then_with(|| a.path.cmp(&b.path))
    }
}

impl CleanupSelection {
    pub(crate) fn sort_category(&mut self, category: CleanupCategoryId, column: CleanupColumn) {
        let Some(group) = self.groups.iter_mut().find(|g| g.category == category) else {
            return;
        };
        group.sort = group.sort.next(column);
        let candidates = &self.candidates;
        self.display_order[group.range.clone()]
            .sort_unstable_by(|&a, &b| group.sort.compare(&candidates[a], &candidates[b]));
    }

    pub(crate) fn candidate_index(&self, display_index: usize) -> usize {
        self.display_order[display_index]
    }
}
