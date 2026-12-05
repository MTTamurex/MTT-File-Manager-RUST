//! Process-wide view of the drives whose indexing the user turned off.
//!
//! The search service owns the setting. The app keeps a copy here so worker
//! threads can check it without locks or IPC.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

use mtt_search_protocol::{drive_bit, drive_letters, drive_mask};

static DISABLED: AtomicU32 = AtomicU32::new(0);
/// Drives turned back on whose index the service may still be rebuilding.
static REINDEXING: AtomicU32 = AtomicU32::new(0);
static KNOWN: AtomicBool = AtomicBool::new(false);
/// Bumped by every change this app saves, so a read that started before the
/// save cannot overwrite it with the older set.
static VERSION: AtomicU64 = AtomicU64::new(0);
/// Serializes writers of `DISABLED`, `REINDEXING` and `VERSION`.
static WRITE: Mutex<()> = Mutex::new(());

/// Whether the setting has been read from the service at least once.
pub fn is_known() -> bool {
    KNOWN.load(Ordering::Acquire)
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

pub fn disabled_letters() -> Vec<char> {
    drive_letters(DISABLED.load(Ordering::Acquire))
}

/// Records that the service refused a request because the drive of `path`
/// has indexing off, for when this copy was not up to date.
pub fn mark_disabled_for_path(path: &Path) {
    if let Some(bit) = path_bit(path) {
        let _guard = lock_writes();
        DISABLED.fetch_or(bit, Ordering::AcqRel);
        REINDEXING.fetch_and(!bit, Ordering::AcqRel);
    }
}

/// Reads the set from the service. Keeps the previous copy on failure, and
/// drops the answer when this app saved a change while it was in flight.
pub fn refresh_from_service() -> Result<(), String> {
    let version = VERSION.load(Ordering::Acquire);
    let letters = crate::infrastructure::global_search::get_indexing_drives()?;
    let _guard = lock_writes();
    if VERSION.load(Ordering::Acquire) == version {
        apply(drive_mask(&letters));
    }
    Ok(())
}

/// Sends a new set to the service and stores the set it applied.
pub fn save_to_service(disabled: Vec<char>) -> Result<(), String> {
    // Bumped before the request: a refresh racing with it must not win.
    VERSION.fetch_add(1, Ordering::AcqRel);
    let applied = crate::infrastructure::global_search::set_indexing_drives(disabled)?;
    let _guard = lock_writes();
    VERSION.fetch_add(1, Ordering::AcqRel);
    apply(drive_mask(&applied));
    Ok(())
}

/// Caller holds `WRITE`.
fn apply(mask: u32) {
    let previous = DISABLED.swap(mask, Ordering::AcqRel);
    let was_known = KNOWN.swap(true, Ordering::AcqRel);
    let turned_on = if was_known { previous & !mask } else { 0 };
    let reindexing = (REINDEXING.load(Ordering::Acquire) | turned_on) & !mask;
    REINDEXING.store(reindexing, Ordering::Release);
}

fn lock_writes() -> std::sync::MutexGuard<'static, ()> {
    WRITE.lock().unwrap_or_else(|error| error.into_inner())
}

fn path_bit(path: &Path) -> Option<u32> {
    crate::infrastructure::windows::extract_drive_letter(path).and_then(drive_bit)
}
