//! Items collected from any folder for a later copy, move or drag.
//!
//! The shelf lasts for the session. A transfer started from it reports back
//! which items still need to be transferred; only those stay on the shelf.

mod selection;

use crate::infrastructure::windows::shell_operations::comparable_path;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShelfTransferKind {
    Copy,
    Move,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShelfScope {
    SelectionOrAll,
    All,
}

/// What a finished transfer tells the shelf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShelfSettlement {
    /// Another program took over the transfer; its result is not known.
    Unknown,
    Known {
        /// Every item was transferred: none failed, was skipped or cancelled.
        clean: bool,
        /// Submitted sources that still exist after the transfer.
        remaining: Vec<PathBuf>,
    },
}

/// A shelf entry. Its kind and size are recorded when it is added, so
/// drawing the shelf needs no disk access.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShelfItem {
    pub path: PathBuf,
    pub is_dir: bool,
    /// A file's size; `None` for a folder, whose size is never walked.
    pub size: Option<u64>,
}

#[derive(Debug)]
struct PendingTransfer {
    token: u64,
    kind: ShelfTransferKind,
    paths: Vec<PathBuf>,
}

#[derive(Debug, Default)]
pub struct ShelfState {
    items: Vec<ShelfItem>,
    pending: Vec<PendingTransfer>,
    next_token: u64,
    /// The dock is shown below the file panels; the status bar opens it.
    pub open: bool,
    /// Comparable keys of the items selected in the dock.
    selected: HashSet<String>,
    /// Where a range selection starts.
    anchor: Option<usize>,
}

impl ShelfState {
    pub fn items(&self) -> &[ShelfItem] {
        &self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Appends the paths not already on the shelf, keeping their order.
    /// Returns how many were added.
    pub fn add(&mut self, items: impl IntoIterator<Item = ShelfItem>) -> usize {
        let mut known: HashSet<String> = self
            .items
            .iter()
            .map(|item| comparable_path(&item.path))
            .collect();
        let before = self.items.len();
        for item in items {
            if known.insert(comparable_path(&item.path)) {
                self.items.push(item);
            }
        }
        self.items.len() - before
    }

    pub fn remove(&mut self, path: &Path) {
        let key = comparable_path(path);
        self.items.retain(|item| comparable_path(&item.path) != key);
        self.prune_selection();
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.prune_selection();
    }

    /// Records a transfer of `paths`, shelf items such as the selection or a
    /// drag, and returns the token the worker reports back with, or `None`
    /// when there is nothing to transfer.
    pub fn begin_transfer_of(
        &mut self,
        kind: ShelfTransferKind,
        paths: Vec<PathBuf>,
    ) -> Option<(u64, Vec<PathBuf>)> {
        if paths.is_empty() {
            return None;
        }
        self.next_token += 1;
        let token = self.next_token;
        self.pending.push(PendingTransfer {
            token,
            kind,
            paths: paths.clone(),
        });
        Some((token, paths))
    }

    /// A transfer could not be dispatched; nothing will report back.
    pub fn abandon_transfer(&mut self, token: u64) {
        self.pending.retain(|pending| pending.token != token);
    }

    /// Applies a finished transfer's result. A move keeps the items still at
    /// their source. A copy empties the items it took only when every one
    /// was transferred. An unknown result keeps everything.
    pub fn settle(&mut self, token: u64, settlement: ShelfSettlement) {
        let Some(index) = self.pending.iter().position(|p| p.token == token) else {
            return;
        };
        let pending = self.pending.remove(index);
        let ShelfSettlement::Known { clean, remaining } = settlement else {
            return;
        };
        let remaining: HashSet<String> = remaining.iter().map(|p| comparable_path(p)).collect();
        let done: HashSet<String> = pending
            .paths
            .iter()
            .map(|p| comparable_path(p))
            .filter(|key| match pending.kind {
                ShelfTransferKind::Move => !remaining.contains(key),
                ShelfTransferKind::Copy => clean,
            })
            .collect();
        self.items
            .retain(|item| !done.contains(&comparable_path(&item.path)));
        self.prune_selection();
    }
}

#[cfg(test)]
mod tests;
