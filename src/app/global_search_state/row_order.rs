//! The order of the rows on screen, as indices into the results. The local
//! engines list their filtered and sorted indices; the virtual Everything list
//! is rows `0..len` in Everything's own order, never materialized.

use std::collections::HashSet;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RowOrder {
    Indices(Vec<usize>),
    /// Row `n` is result `n`.
    Rows(usize),
}

impl Default for RowOrder {
    fn default() -> Self {
        Self::Indices(Vec::new())
    }
}

impl From<Vec<usize>> for RowOrder {
    fn from(indices: Vec<usize>) -> Self {
        Self::Indices(indices)
    }
}

impl RowOrder {
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Indices(indices) => indices.len(),
            Self::Rows(len) => *len,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The result shown at `position`.
    pub(crate) fn get(&self, position: usize) -> Option<usize> {
        match self {
            Self::Indices(indices) => indices.get(position).copied(),
            Self::Rows(len) => (position < *len).then_some(position),
        }
    }

    pub(crate) fn first(&self) -> Option<usize> {
        self.get(0)
    }

    /// Where result `index` is shown.
    pub(crate) fn position(&self, index: usize) -> Option<usize> {
        match self {
            // Sorted views are not in index order, so this is a scan.
            Self::Indices(indices) => indices.iter().position(|&shown| shown == index),
            Self::Rows(len) => (index < *len).then_some(index),
        }
    }

    pub(crate) fn contains(&self, index: usize) -> bool {
        match self {
            Self::Indices(indices) => indices.contains(&index),
            Self::Rows(len) => index < *len,
        }
    }

    /// The results shown at `positions`.
    pub(crate) fn range(&self, positions: Range<usize>) -> Vec<usize> {
        match self {
            Self::Indices(indices) => indices
                .get(positions.start.min(indices.len())..positions.end.min(indices.len()))
                .unwrap_or_default()
                .to_vec(),
            Self::Rows(len) => (positions.start..positions.end.min(*len)).collect(),
        }
    }

    /// The `selected` results in display order, without walking every row of
    /// a virtual list.
    pub(crate) fn in_order(&self, selected: &HashSet<usize>) -> Vec<usize> {
        match self {
            Self::Indices(indices) => indices
                .iter()
                .copied()
                .filter(|index| selected.contains(index))
                .collect(),
            Self::Rows(len) => {
                let mut rows: Vec<_> = selected.iter().copied().filter(|&row| row < *len).collect();
                rows.sort_unstable();
                rows
            }
        }
    }

    pub(crate) fn into_indices(self) -> Vec<usize> {
        match self {
            Self::Indices(indices) => indices,
            Self::Rows(_) => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indices_keep_their_display_order() {
        let order = RowOrder::from(vec![7, 2, 9]);
        assert_eq!(
            (order.len(), order.get(1), order.first()),
            (3, Some(2), Some(7))
        );
        assert_eq!(order.position(9), Some(2));
        assert!(order.contains(2) && !order.contains(3));
        assert_eq!(order.range(1..5), [2, 9]);
        assert_eq!(order.in_order(&HashSet::from([9, 7])), [7, 9]);
    }

    #[test]
    fn rows_are_their_own_positions() {
        let order = RowOrder::Rows(2_000_000);
        assert_eq!(order.get(1_999_999), Some(1_999_999));
        assert_eq!(order.get(2_000_000), None);
        assert_eq!(order.position(42), Some(42));
        assert!(!order.contains(2_000_000));
        assert_eq!(order.range(1_999_998..2_000_005), [1_999_998, 1_999_999]);
        assert_eq!(order.in_order(&HashSet::from([30, 4, 2_000_001])), [4, 30]);
        assert!(order.into_indices().is_empty());
    }
}
