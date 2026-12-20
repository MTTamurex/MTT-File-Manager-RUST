//! Coordination between ordinary cache writes and a whole-cache clear.
//!
//! A clear holds the SQLite write lock for its full DELETE and VACUUM on a
//! connection of its own. Writers wait at this gate instead of failing with
//! SQLITE_BUSY. Invalidations, which UI code also issues, never wait: while a
//! clear runs, here or in another app window, they are recorded and applied
//! by the next write to that file, from whichever cache instance makes it. Until then readers treat the rows
//! they cover as missing, so a refresh never gets the old image back.

use super::cleanup::normalize_cache_path;
use super::ThumbnailDiskCache;
use parking_lot::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};
use rusqlite::{Connection, ErrorCode, TransactionBehavior};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::time::Duration;

mod updates;

/// Shared by every cache instance: they may open the same database file.
static CLEAR_GATE: RwLock<()> = parking_lot::const_rwlock(());

/// Long enough to outlast an ordinary write by another app window, short
/// enough not to freeze the UI behind a clear there.
pub(super) const BRIEF_WAIT: Duration = Duration::from_millis(200);

/// Invalidations recorded during a clear, with the database file they are for.
static DEFERRED: Mutex<Vec<(PathBuf, DeferredWrite)>> = parking_lot::const_mutex(Vec::new());

/// Invalidation that arrived while a clear held the database.
#[derive(Clone, Debug)]
pub(super) enum DeferredWrite {
    RemovePath(PathBuf),
    RemoveFolderPreview(PathBuf),
}

/// The shared writer connection, held while no clear runs.
pub(super) struct WriteGuard<'a> {
    // Field order: release the connection before the gate.
    db: MutexGuard<'a, Connection>,
    _gate: RwLockReadGuard<'static, ()>,
}

impl Deref for WriteGuard<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.db
    }
}

impl DerefMut for WriteGuard<'_> {
    fn deref_mut(&mut self) -> &mut Connection {
        &mut self.db
    }
}

/// Held by a clear for its whole run; waits for writes in progress.
pub(super) fn exclusive() -> RwLockWriteGuard<'static, ()> {
    CLEAR_GATE.write()
}

impl ThumbnailDiskCache {
    /// Writer connection; waits while a clear runs. Never call it while
    /// already holding a guard: a waiting clear would deadlock the pair.
    pub(super) fn write_lock(&self) -> WriteGuard<'_> {
        let gate = CLEAR_GATE.read();
        self.guard(gate, self.writer.lock())
    }

    /// Applies held-back removals if the file is free right now: they never
    /// make a write wait, and the next write retries them.
    fn guard<'a>(
        &self,
        gate: RwLockReadGuard<'static, ()>,
        mut db: MutexGuard<'a, Connection>,
    ) -> WriteGuard<'a> {
        self.apply_deferred(&mut db);
        WriteGuard { db, _gate: gate }
    }

    /// Runs `write` now, or records it for a later write while a clear holds
    /// the database: one in this process (at the gate) or in another app
    /// window (SQLite stays busy past `BRIEF_WAIT`). Waits at most that long,
    /// and not at all while earlier removals are still held back, so a burst
    /// of removals from UI code pays the wait once.
    pub(super) fn write_or_defer(&self, write: DeferredWrite) {
        let Some(file) = self.active_db_path.clone() else {
            // In-memory clears never compact, and no other process shares it.
            if let Err(error) = run_writes(&mut self.write_lock(), &[&write]) {
                log::warn!("[Cache] Removing stored previews failed: {:?}", error);
            }
            return;
        };
        let Some(gate) = CLEAR_GATE.try_read() else {
            DEFERRED.lock().push((file, write));
            return;
        };
        // While removals are held back, a worker may hold the writer through
        // its own busy waits: join the queue instead of waiting for it.
        let writer = if has_pending(&file) {
            match self.writer.try_lock() {
                Some(writer) => writer,
                None => {
                    DEFERRED.lock().push((file, write));
                    return;
                }
            }
        } else {
            self.writer.lock()
        };
        let mut db = self.guard(gate, writer);
        let mut deferred = DEFERRED.lock();
        // Opening the guard just tried them: the file is still busy.
        if deferred.iter().any(|(entry_file, _)| *entry_file == file) {
            deferred.push((file, write));
            return;
        }
        drop(deferred);
        match with_busy_wait(&mut db, BRIEF_WAIT, |db| run_writes(db, &[&write])) {
            Ok(()) => {}
            Err(error) if is_busy(&error) => DEFERRED.lock().push((file, write)),
            Err(error) => log::warn!("[Cache] Removing stored previews failed: {:?}", error),
        }
    }

    /// Applies invalidations recorded for this file while a clear ran.
    pub(super) fn flush_deferred(&self) {
        let pending = self
            .active_db_path
            .as_ref()
            .is_some_and(|path| DEFERRED.lock().iter().any(|(file, _)| file == path));
        if pending {
            drop(self.write_lock());
        }
    }

    /// Removals held back for this file, for a clear to run with its own
    /// deletes. Only call while holding `exclusive()`: nothing can apply them
    /// meanwhile, and new ones are only appended.
    pub(super) fn held_back_removals(&self) -> Vec<DeferredWrite> {
        let Some(file) = self.active_db_path.as_ref() else {
            return Vec::new();
        };
        DEFERRED
            .lock()
            .iter()
            .filter(|(entry_file, _)| entry_file == file)
            .map(|(_, write)| write.clone())
            .collect()
    }

    /// Forgets the first `count` removals held back for this file once a clear
    /// committed them. Same `exclusive()` rule as `held_back_removals`.
    pub(super) fn forget_held_back_removals(&self, count: usize) {
        let Some(file) = self.active_db_path.as_ref() else {
            return;
        };
        let mut left = count;
        DEFERRED.lock().retain(|(entry_file, _)| {
            if left > 0 && entry_file == file {
                left -= 1;
                false
            } else {
                true
            }
        });
    }

    /// True while a recorded removal covers this file's stored thumbnail.
    pub(super) fn thumbnail_removal_pending(&self, path: &Path) -> bool {
        self.removal_pending(path, false)
    }

    /// True while a recorded removal covers this folder's stored previews.
    pub(super) fn folder_preview_removal_pending(&self, folder: &Path) -> bool {
        self.removal_pending(folder, true)
    }

    fn removal_pending(&self, path: &Path, folder_preview: bool) -> bool {
        let Some(file) = self.active_db_path.as_ref() else {
            return false;
        };
        let deferred = DEFERRED.lock();
        if deferred.is_empty() {
            return false;
        }
        let normalized = normalize_cache_path(path);
        deferred.iter().any(|(db, write)| {
            db == file
                && match write {
                    DeferredWrite::RemovePath(root) => {
                        removes_path(&normalized, &normalize_cache_path(root))
                    }
                    DeferredWrite::RemoveFolderPreview(folder) => {
                        folder_preview && folder.as_path() == path
                    }
                }
        })
    }

    /// Applies the removals recorded for this file. The list stays locked
    /// until they are committed, so a reader sees each one either recorded or
    /// done. They stay recorded while another process still holds the file.
    fn apply_deferred(&self, db: &mut Connection) {
        let Some(file) = self.active_db_path.as_ref() else {
            return;
        };
        let mut deferred = DEFERRED.lock();
        if !deferred.iter().any(|(entry_file, _)| entry_file == file) {
            return;
        }
        let (mine, mut others): (Vec<_>, Vec<_>) = std::mem::take(&mut *deferred)
            .into_iter()
            .partition(|(entry_file, _)| entry_file == file);
        let writes: Vec<&DeferredWrite> = mine.iter().map(|(_, write)| write).collect();
        match with_busy_wait(db, Duration::ZERO, |db| run_writes(db, &writes)) {
            Ok(()) => {}
            Err(error) if is_busy(&error) => others.extend(mine),
            Err(error) => log::warn!("[Cache] Applying held-back removals failed: {:?}", error),
        }
        *deferred = others;
    }
}

fn has_pending(file: &Path) -> bool {
    DEFERRED
        .lock()
        .iter()
        .any(|(entry_file, _)| entry_file == file)
}

/// All removals in one transaction. IMMEDIATE takes the write lock up front,
/// so a database held elsewhere is reported busy before anything changes.
fn run_writes(db: &mut Connection, writes: &[&DeferredWrite]) -> rusqlite::Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    apply_writes(&tx, writes.iter().copied());
    tx.commit()
}

/// Runs removals inside the caller's transaction.
pub(super) fn apply_writes<'a>(
    db: &Connection,
    writes: impl IntoIterator<Item = &'a DeferredWrite>,
) {
    for write in writes {
        match write {
            DeferredWrite::RemovePath(path) => ThumbnailDiskCache::delete_path_rows(db, path),
            DeferredWrite::RemoveFolderPreview(folder) => {
                ThumbnailDiskCache::delete_folder_preview_rows(db, folder)
            }
        }
    }
}

/// Runs `write` with SQLite's busy wait set to `wait`, then restores it.
fn with_busy_wait<T>(
    db: &mut Connection,
    wait: Duration,
    write: impl FnOnce(&mut Connection) -> rusqlite::Result<T>,
) -> rusqlite::Result<T> {
    let previous_ms: i64 = db.query_row("PRAGMA busy_timeout", [], |row| row.get(0))?;
    db.busy_timeout(wait)?;
    let result = write(db);
    let restored = db.busy_timeout(Duration::from_millis(previous_ms.max(0) as u64));
    let value = result?;
    restored?;
    Ok(value)
}

/// True when a cache write failed only because the file was held elsewhere,
/// such as by a clear in another app window. The entry is simply made again.
pub(crate) fn is_busy_write_error(error: &(dyn std::error::Error + 'static)) -> bool {
    error.downcast_ref::<rusqlite::Error>().is_some_and(is_busy)
}

fn is_busy(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

/// Same match as `delete_path_rows`: the path itself, or anything below it
/// (SQLite LIKE ignores ASCII case).
fn removes_path(path: &str, root: &str) -> bool {
    if path == root {
        return true;
    }
    let root = root.trim_end_matches('\\');
    path.get(..root.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(root))
        && path.as_bytes().get(root.len()) == Some(&b'\\')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalidation_during_a_clear_is_applied_by_the_next_write() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).expect("create cache");
        cache
            .writer
            .lock()
            .execute(
                "INSERT INTO folder_previews (folder_path, data, width, height, created_at)
                 VALUES ('folder', x'00', 1, 1, 0)",
                [],
            )
            .expect("put folder preview");
        let count = || -> i64 {
            cache
                .writer
                .lock()
                .query_row("SELECT COUNT(*) FROM folder_previews", [], |row| row.get(0))
                .expect("count rows")
        };

        let gate = exclusive();
        // Must return at once instead of waiting for the gate.
        cache.remove_folder_preview_cache(std::path::Path::new("folder"));
        assert_eq!(count(), 1);
        drop(gate);

        cache.flush_deferred();
        assert_eq!(count(), 0);
    }

    #[test]
    fn rows_waiting_for_removal_read_as_missing() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).expect("create cache");
        let folder = dir.path().join("folder");
        let photo = folder.join("photo.jpg");
        let other = dir.path().join("other.jpg");
        let pixels = [255u8, 0, 0, 255].repeat(4);
        for path in [&photo, &other] {
            cache
                .put(path, std::time::UNIX_EPOCH, 128, &pixels, 2, 2)
                .expect("put thumbnail");
        }

        let gate = exclusive();
        cache.remove_cache_for_path(&folder);
        // The rows are still stored, but a refresh must not get them back.
        assert!(cache.get_latest(&photo).is_none());
        assert!(cache.get_latest(&other).is_some());
        let batch = cache.get_latest_batch(&[photo.clone(), other.clone()]);
        assert!(batch[0].is_none() && batch[1].is_some());
        drop(gate);

        cache.flush_deferred();
        assert!(cache.get_latest(&photo).is_none());
        assert!(cache.get_latest(&other).is_some());
    }

    #[test]
    fn removal_match_follows_the_stored_delete() {
        assert!(removes_path(r"C:\Media\a.jpg", r"C:\Media\a.jpg"));
        assert!(removes_path(r"C:\media\a.jpg", r"C:\Media"));
        assert!(removes_path(r"C:\Media\sub\a.jpg", r"C:\Media\"));
        assert!(!removes_path(r"C:\Media2\a.jpg", r"C:\Media"));
        assert!(!removes_path(r"C:\Med", r"C:\Media"));
    }

    #[test]
    fn a_database_held_by_another_process_defers_after_a_brief_wait() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).expect("create cache");
        let folder = std::path::Path::new("folder");
        cache
            .writer
            .lock()
            .execute(
                "INSERT INTO folder_previews (folder_path, data, width, height, created_at)
                 VALUES ('folder', x'00', 1, 1, 0)",
                [],
            )
            .expect("put folder preview");
        // Stands in for another app window clearing the same file.
        let other = Connection::open(cache.active_db_path.clone().expect("on disk"))
            .expect("open second connection");
        other
            .execute_batch("BEGIN IMMEDIATE")
            .expect("hold the write lock");

        let started = std::time::Instant::now();
        cache.remove_folder_preview_cache(folder);
        // Only the first removal of a burst waits; the rest join it at once.
        for index in 0..20 {
            cache.remove_folder_preview_cache(
                &std::path::Path::new("other").join(index.to_string()),
            );
        }
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(cache.folder_preview_removal_pending(folder));
        // Still held: the next write keeps the removal instead of losing it.
        cache.flush_deferred();
        assert!(cache.folder_preview_removal_pending(folder));

        other.execute_batch("ROLLBACK").expect("release the lock");
        cache.flush_deferred();
        assert!(!cache.folder_preview_removal_pending(folder));
        let rows: i64 = cache
            .writer
            .lock()
            .query_row("SELECT COUNT(*) FROM folder_previews", [], |row| row.get(0))
            .expect("count rows");
        assert_eq!(rows, 0);
    }

    #[test]
    fn held_back_removals_do_not_wait_for_a_busy_worker() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).expect("create cache");
        let other = Connection::open(cache.active_db_path.clone().expect("on disk"))
            .expect("open second connection");
        other
            .execute_batch("BEGIN IMMEDIATE")
            .expect("hold the write lock");
        // The first removal finds the file busy and is held back.
        cache.remove_folder_preview_cache(std::path::Path::new("first"));

        let (taken, writer_taken) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            // Stands in for a worker stuck in its own busy wait.
            scope.spawn(|| {
                let _writer = cache.writer.lock();
                taken.send(()).expect("signal");
                std::thread::sleep(Duration::from_secs(2));
            });
            writer_taken.recv().expect("worker holds the writer");
            let started = std::time::Instant::now();
            for index in 0..20 {
                cache.remove_folder_preview_cache(
                    &std::path::Path::new("next").join(index.to_string()),
                );
            }
            assert!(started.elapsed() < Duration::from_secs(1));
        });
        assert!(
            cache.folder_preview_removal_pending(std::path::Path::new("next").join("19").as_path())
        );
        other.execute_batch("ROLLBACK").expect("release the lock");
    }

    #[test]
    fn a_write_gives_up_quickly_on_a_database_held_by_another_process() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).expect("create cache");
        let other = Connection::open(cache.active_db_path.clone().expect("on disk"))
            .expect("open second connection");
        other
            .execute_batch("BEGIN IMMEDIATE")
            .expect("hold the write lock");
        let pixels = [255u8, 0, 0, 255].repeat(4);
        let started = std::time::Instant::now();
        // The shared writer must not stay taken for the default 5 s.
        let stored = cache.put(
            std::path::Path::new("photo.jpg"),
            std::time::UNIX_EPOCH,
            128,
            &pixels,
            2,
            2,
        );
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(stored.is_err_and(|error| is_busy_write_error(error.as_ref())));
        other.execute_batch("ROLLBACK").expect("release the lock");
    }

    #[test]
    fn invalidation_deferred_by_another_instance_is_applied_after_the_clear() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let clearing = ThumbnailDiskCache::new(dir.path().to_path_buf()).expect("create cache");
        let other = ThumbnailDiskCache::new(dir.path().to_path_buf()).expect("open second");
        clearing
            .writer
            .lock()
            .execute(
                "INSERT INTO folder_previews (folder_path, data, width, height, created_at)
                 VALUES ('folder', x'00', 1, 1, 0)",
                [],
            )
            .expect("put folder preview");

        let gate = exclusive();
        other.remove_folder_preview_cache(std::path::Path::new("folder"));
        drop(gate);

        // The instance that ran the clear applies it, not only its owner.
        clearing.flush_deferred();
        let rows: i64 = clearing
            .writer
            .lock()
            .query_row("SELECT COUNT(*) FROM folder_previews", [], |row| row.get(0))
            .expect("count rows");
        assert_eq!(rows, 0);
    }
}
