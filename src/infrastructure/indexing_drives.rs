//! Process-wide view of which drives the search service indexes.
//!
//! The search service owns the setting. The app keeps a copy here so worker
//! threads can check it without locks or IPC.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use mtt_search_protocol::{drive_bit, IndexingDriveSelection, IndexingDrivesState};

/// `IndexingDriveSelection::disabled_mask()` of the copy, plus drives the
/// service refused before this copy knew about them.
static DISABLED: AtomicU32 = AtomicU32::new(0);
/// Drives turned back on whose index the service may still be rebuilding.
static REINDEXING: AtomicU32 = AtomicU32::new(0);
static KNOWN: AtomicBool = AtomicBool::new(false);
/// `IndexingDrivesState::to_index` of the last answer, or `NOT_DISCOVERED`.
static TO_INDEX: AtomicU64 = AtomicU64::new(NOT_DISCOVERED);
const NOT_DISCOVERED: u64 = u64::MAX;
/// Bumped by every change this app saves, so a read that started before the
/// save cannot overwrite it with the older selection.
static VERSION: AtomicU64 = AtomicU64::new(0);
/// The copy itself; its lock also serializes writers of the atomics above.
static SELECTION: Mutex<IndexingDriveSelection> = Mutex::new(IndexingDriveSelection {
    index_by_default: true,
    exceptions: 0,
});

/// Whether the setting has been read from the service at least once.
pub fn is_known() -> bool {
    KNOWN.load(Ordering::Acquire)
}

pub fn selection() -> IndexingDriveSelection {
    *lock_selection()
}

/// Whether the service found no drive to index, so an empty volume list is
/// final rather than a service still starting. The service decides: drives
/// can be turned off one by one, and drives it cannot see do not count.
pub fn indexes_nothing() -> bool {
    TO_INDEX.load(Ordering::Acquire) == 0
}

/// Only try optional queries on drives the service has already discovered.
pub(crate) fn covers_path(path: &Path) -> bool {
    covered_by(
        path,
        TO_INDEX.load(Ordering::Acquire),
        DISABLED.load(Ordering::Acquire),
    )
}

fn covered_by(path: &Path, mask: u64, disabled: u32) -> bool {
    mask != NOT_DISCOVERED
        && path_bit(path).is_some_and(|bit| mask & u64::from(bit) != 0 && disabled & bit == 0)
}

/// Drives whose indexing is off, one bit per letter.
pub fn disabled_mask() -> u32 {
    DISABLED.load(Ordering::Acquire)
}

pub fn is_disabled(letter: char) -> bool {
    drive_bit(letter).is_some_and(|bit| DISABLED.load(Ordering::Acquire) & bit != 0)
}

/// Whether `path` lies on a drive whose indexing is off.
pub fn is_disabled_for_path(path: &Path) -> bool {
    path_bit(path).is_some_and(|bit| DISABLED.load(Ordering::Acquire) & bit != 0)
}

/// Whether `path` lies on a drive turned back on whose index has not served
/// a request yet.
pub fn is_reindexing_for_path(path: &Path) -> bool {
    path_bit(path).is_some_and(|bit| REINDEXING.load(Ordering::Acquire) & bit != 0)
}

/// The service answered from the index of the drive of `path` again.
pub fn finish_reindex_for_path(path: &Path) {
    if let Some(bit) = path_bit(path) {
        REINDEXING.fetch_and(!bit, Ordering::AcqRel);
    }
}

/// Records that the service refused a request because the drive of `path`
/// has indexing off, for when this copy was not up to date.
pub fn mark_disabled_for_path(path: &Path) {
    if let Some(bit) = path_bit(path) {
        let _guard = lock_selection();
        DISABLED.fetch_or(bit, Ordering::AcqRel);
        REINDEXING.fetch_and(!bit, Ordering::AcqRel);
    }
}

/// Reads the selection from the service. Keeps the previous copy on
/// failure, and drops the answer when this app saved a change while it was
/// in flight.
pub fn refresh_from_service() -> Result<(), String> {
    let version = VERSION.load(Ordering::Acquire);
    let state = crate::infrastructure::global_search::get_indexing_drives()?;
    let mut current = lock_selection();
    if VERSION.load(Ordering::Acquire) == version {
        apply(&mut current, state);
    }
    Ok(())
}

/// Sends a new selection to the service and stores the one it applied.
pub fn save_to_service(selection: IndexingDriveSelection) -> Result<(), String> {
    // Bumped before the request: a refresh racing with it must not win.
    VERSION.fetch_add(1, Ordering::AcqRel);
    let state = crate::infrastructure::global_search::set_indexing_drives(selection)?;
    let mut current = lock_selection();
    VERSION.fetch_add(1, Ordering::AcqRel);
    apply(&mut current, state);
    Ok(())
}

fn apply(current: &mut IndexingDriveSelection, state: IndexingDrivesState) {
    let selection = state.selection;
    *current = selection;
    TO_INDEX.store(
        state.to_index.map_or(NOT_DISCOVERED, u64::from),
        Ordering::Release,
    );
    let mask = selection.disabled_mask();
    let previous = DISABLED.swap(mask, Ordering::AcqRel);
    let was_known = KNOWN.swap(true, Ordering::AcqRel);
    let turned_on = if was_known { previous & !mask } else { 0 };
    let reindexing = (REINDEXING.load(Ordering::Acquire) | turned_on) & !mask;
    REINDEXING.store(reindexing, Ordering::Release);
}

fn lock_selection() -> MutexGuard<'static, IndexingDriveSelection> {
    SELECTION.lock().unwrap_or_else(|error| error.into_inner())
}

fn path_bit(path: &Path) -> Option<u32> {
    crate::infrastructure::windows::extract_drive_letter(path).and_then(drive_bit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_queries_require_a_discovered_drive_that_is_still_enabled() {
        let path = Path::new(r"x:\folder");
        let bit = drive_bit('X').unwrap();
        let mask = u64::from(bit);
        assert!(covered_by(path, mask, 0));
        assert!(!covered_by(path, mask, bit));
        assert!(!covered_by(path, NOT_DISCOVERED, 0));
        assert!(!covered_by(path, 0, 0));
        assert!(!covered_by(Path::new(r"Y:\"), mask, 0));
        assert!(!covered_by(Path::new(r"\\server\share"), mask, 0));
    }
}
