//! Which drives the user wants indexed.
//!
//! The selection is machine-wide: a default, which also covers drives
//! attached later, plus the drives that differ from it. It is persisted next
//! to the index data as a short text file, for example:
//!
//! ```text
//! default=on
//! exceptions=DE
//! ```
//!
//! A file holding only letters lists drives turned off, all others indexed.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;

use mtt_search_protocol::{
    drive_bit, drive_letters, drive_mask, IndexingDriveSelection, IndexingDrivesState,
};
use parking_lot::Mutex;

const FILE_NAME: &str = "disabled_drives.txt";

/// `to_index` before the first discovery.
const NOT_DISCOVERED: u64 = u64::MAX;

pub(crate) struct DriveSelection {
    selection: Mutex<IndexingDriveSelection>,
    /// `selection.disabled_mask()`, readable without the lock.
    disabled: AtomicU32,
    /// Disabled drives whose saved index has not been deleted yet.
    pending_purge: AtomicU32,
    path: OnceLock<PathBuf>,
    /// Drives the last discovery found and indexes, or `NOT_DISCOVERED`.
    to_index: AtomicU64,
}

impl Default for DriveSelection {
    fn default() -> Self {
        Self {
            selection: Mutex::default(),
            disabled: AtomicU32::new(0),
            pending_purge: AtomicU32::new(0),
            path: OnceLock::new(),
            to_index: AtomicU64::new(NOT_DISCOVERED),
        }
    }
}

impl DriveSelection {
    /// Reads the persisted selection from `dir`. A missing or unreadable file
    /// means every drive is indexed.
    pub(crate) fn load(&self, dir: &Path) {
        let path = dir.join(FILE_NAME);
        let selection = match std::fs::read_to_string(&path) {
            Ok(text) => parse(&text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                IndexingDriveSelection::default()
            }
            Err(error) => {
                eprintln!("[SERVICE] Cannot read indexing drive selection: {error}");
                IndexingDriveSelection::default()
            }
        };
        let _ = self.path.set(path);
        let mut current = self.selection.lock();
        *current = selection;
        let disabled = selection.disabled_mask();
        self.disabled.store(disabled, Ordering::Release);
        // Indexes of drives disabled before a restart may still be on disk.
        self.pending_purge.fetch_or(disabled, Ordering::AcqRel);
    }

    pub(crate) fn is_disabled(&self, letter: char) -> bool {
        drive_bit(letter).is_some_and(|bit| self.disabled.load(Ordering::Acquire) & bit != 0)
    }

    pub(crate) fn selection(&self) -> IndexingDriveSelection {
        *self.selection.lock()
    }

    /// The selection, plus the drives the last discovery found to index.
    pub(crate) fn state(&self) -> IndexingDrivesState {
        let to_index = self.to_index.load(Ordering::Acquire);
        IndexingDrivesState {
            selection: self.selection(),
            to_index: (to_index != NOT_DISCOVERED).then_some(to_index as u32),
        }
    }

    /// Called after every volume discovery with the drives it indexes.
    pub(crate) fn record_discovered(&self, letters: &[char]) {
        self.to_index
            .store(u64::from(drive_mask(letters)), Ordering::Release);
    }

    /// Persists and applies a new selection.
    pub(crate) fn set(&self, selection: IndexingDriveSelection) -> Result<(), String> {
        let mut current = self.selection.lock();
        if let Some(path) = self.path.get() {
            write_atomically(path, &format(&selection))?;
        }
        *current = selection;
        let disabled = selection.disabled_mask();
        let previous = self.disabled.swap(disabled, Ordering::AcqRel);
        // A drive turned back on before its purge keeps its index.
        self.pending_purge
            .fetch_or(disabled & !previous, Ordering::AcqRel);
        self.pending_purge.fetch_and(disabled, Ordering::AcqRel);
        Ok(())
    }

    /// Disabled drives whose index can be deleted now, removed from the
    /// pending set. `is_busy` reports drives whose indexer is still running.
    pub(crate) fn take_purgeable(&self, mut is_busy: impl FnMut(char) -> bool) -> Vec<char> {
        let pending =
            self.pending_purge.load(Ordering::Acquire) & self.disabled.load(Ordering::Acquire);
        let ready: Vec<char> = drive_letters(pending)
            .into_iter()
            .filter(|&letter| !is_busy(letter))
            .collect();
        let ready_mask = drive_mask(&ready);
        self.pending_purge.fetch_and(!ready_mask, Ordering::AcqRel);
        ready
    }

    /// Puts a drive back in the pending set after a failed purge.
    pub(crate) fn retry_purge(&self, letter: char) {
        if let Some(bit) = drive_bit(letter) {
            self.pending_purge.fetch_or(bit, Ordering::AcqRel);
        }
    }
}

fn parse(text: &str) -> IndexingDriveSelection {
    let mut selection = IndexingDriveSelection::default();
    for line in text.lines().map(str::trim) {
        if let Some(value) = line.strip_prefix("default=") {
            selection.index_by_default = value != "off";
        } else {
            let letters = line.strip_prefix("exceptions=").unwrap_or(line);
            selection.exceptions |= drive_mask(&letters.chars().collect::<Vec<_>>());
        }
    }
    selection
}

fn format(selection: &IndexingDriveSelection) -> String {
    let default = if selection.index_by_default {
        "on"
    } else {
        "off"
    };
    let exceptions: String = drive_letters(selection.exceptions).into_iter().collect();
    format!("default={default}\nexceptions={exceptions}\n")
}

fn write_atomically(path: &Path, contents: &str) -> Result<(), String> {
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, contents)
        .and_then(|()| std::fs::rename(&temp, path))
        .map_err(|error| {
            let _ = std::fs::remove_file(&temp);
            format!("Cannot save indexing drive selection: {error}")
        })
}

#[cfg(test)]
mod tests;
