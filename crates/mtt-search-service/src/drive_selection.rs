//! Drives whose indexing the user turned off.
//!
//! The set is machine-wide, persisted next to the index data as a short text
//! file holding the disabled drive letters (for example `DE`). Drives not in
//! the set are indexed, so newly attached drives are indexed by default.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use mtt_search_protocol::{drive_bit, drive_letters, drive_mask};
use parking_lot::Mutex;

const FILE_NAME: &str = "disabled_drives.txt";

#[derive(Default)]
pub(crate) struct DriveSelection {
    disabled: AtomicU32,
    /// Disabled drives whose saved index has not been deleted yet.
    pending_purge: AtomicU32,
    path: OnceLock<PathBuf>,
    /// Serializes `set` so the file and the mask never disagree.
    write_lock: Mutex<()>,
}

impl DriveSelection {
    /// Reads the persisted set from `dir`. A missing or unreadable file means
    /// every drive is indexed.
    pub(crate) fn load(&self, dir: &Path) {
        let path = dir.join(FILE_NAME);
        let mask = match std::fs::read_to_string(&path) {
            Ok(text) => drive_mask(&text.chars().collect::<Vec<_>>()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
            Err(error) => {
                eprintln!("[SERVICE] Cannot read disabled drive list: {error}");
                0
            }
        };
        let _ = self.path.set(path);
        self.disabled.store(mask, Ordering::Release);
        // Indexes of drives disabled before a restart may still be on disk.
        self.pending_purge.fetch_or(mask, Ordering::AcqRel);
    }

    pub(crate) fn is_disabled(&self, letter: char) -> bool {
        drive_bit(letter).is_some_and(|bit| self.disabled.load(Ordering::Acquire) & bit != 0)
    }

    pub(crate) fn disabled_letters(&self) -> Vec<char> {
        drive_letters(self.disabled.load(Ordering::Acquire))
    }

    /// Persists and applies a new set of disabled drives.
    pub(crate) fn set(&self, letters: &[char]) -> Result<(), String> {
        let mask = drive_mask(letters);
        let _guard = self.write_lock.lock();
        if let Some(path) = self.path.get() {
            write_atomically(path, &drive_letters(mask).into_iter().collect::<String>())?;
        }
        let previous = self.disabled.swap(mask, Ordering::AcqRel);
        let newly_disabled = mask & !previous;
        // A drive turned back on before its purge keeps its index.
        self.pending_purge
            .fetch_or(newly_disabled, Ordering::AcqRel);
        self.pending_purge.fetch_and(mask, Ordering::AcqRel);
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

fn write_atomically(path: &Path, contents: &str) -> Result<(), String> {
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, contents)
        .and_then(|()| std::fs::rename(&temp, path))
        .map_err(|error| {
            let _ = std::fs::remove_file(&temp);
            format!("Cannot save disabled drive list: {error}")
        })
}

#[cfg(test)]
mod tests;
