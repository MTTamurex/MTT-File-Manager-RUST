//! Operations of this session that Ctrl+Z can reverse, newest last.

use crate::domain::undo::UndoEntry;
use std::collections::VecDeque;
use std::path::PathBuf;

/// The oldest entry is dropped when a new one would exceed this.
pub(crate) const MAX_UNDO_ENTRIES: usize = 50;

#[derive(Default)]
pub(crate) struct UndoHistory {
    entries: VecDeque<UndoEntry>,
    /// Tags of the delete being undone, put back once its items are restored.
    held_tags: Vec<(PathBuf, Vec<i64>)>,
}

impl UndoHistory {
    pub fn record(&mut self, entry: UndoEntry) {
        if self.entries.len() == MAX_UNDO_ENTRIES {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
    }

    pub fn take_last(&mut self) -> Option<UndoEntry> {
        self.entries.pop_back()
    }

    pub fn can_undo(&self) -> bool {
        !self.entries.is_empty()
    }

    pub fn hold_tags(&mut self, tags: Vec<(PathBuf, Vec<i64>)>) {
        self.held_tags = tags;
    }

    pub fn take_held_tags(&mut self) -> Vec<(PathBuf, Vec<i64>)> {
        std::mem::take(&mut self.held_tags)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::undo::RenamedItem;

    fn entry(index: usize) -> UndoEntry {
        UndoEntry::Rename(vec![RenamedItem {
            from: PathBuf::from(format!(r"C:\folder\{index}.txt")),
            to: PathBuf::from(r"C:\folder\renamed.txt"),
            identity: None,
        }])
    }

    #[test]
    fn entries_are_undone_newest_first() {
        let mut history = UndoHistory::default();
        assert!(!history.can_undo());
        history.record(entry(1));
        history.record(entry(2));
        assert!(history.can_undo());
        assert_eq!(history.take_last(), Some(entry(2)));
        assert_eq!(history.take_last(), Some(entry(1)));
        assert_eq!(history.take_last(), None);
    }

    #[test]
    fn the_oldest_entry_is_dropped_at_the_limit() {
        let mut history = UndoHistory::default();
        for index in 0..=MAX_UNDO_ENTRIES {
            history.record(entry(index));
        }
        let mut remaining = Vec::new();
        while let Some(entry) = history.take_last() {
            remaining.push(entry);
        }
        assert_eq!(remaining.len(), MAX_UNDO_ENTRIES);
        assert_eq!(remaining.last(), Some(&entry(1)));
    }
}
