//! Emptying a whole kind of stored preview and giving its space back to the disk.

use super::{write_gate, ThumbnailDiskCache};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long the clear waits for connections outside the gate, such as readers.
const BUSY_TIMEOUT: Duration = Duration::from_secs(10);

/// Result of a clear whose rows were deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClearOutcome {
    /// Bytes the database and its write-ahead log shrank by.
    pub freed_bytes: u64,
    /// False when the file could not be compacted, so the deleted rows still
    /// take space on disk until a later clear succeeds.
    pub space_reclaimed: bool,
    /// VACUUM itself succeeded, even if the log could not be truncated yet.
    pub(super) vacuumed: bool,
}

/// File thumbnails a stored folder preview was built from. A cover recorded
/// for a folder whose previews are gone no longer counts.
macro_rules! covers_in_use {
    () => {
        "SELECT cover_path FROM folder_preview_covers
         WHERE folder_path IN (SELECT folder_path FROM folder_preview_variants)"
    };
}

impl ThumbnailDiskCache {
    /// Deletes every stored file thumbnail and compacts the database.
    /// Folder previews are kept, and so are the images they were built from
    /// while `keep_folder_covers` says folder previews still use them.
    /// Slow on a large cache: call off the UI thread.
    pub fn clear_thumbnails(&self, keep_folder_covers: bool) -> rusqlite::Result<ClearOutcome> {
        if keep_folder_covers {
            self.clear_rows(&[concat!(
                "DELETE FROM thumbnails WHERE path IS NULL OR path NOT IN (",
                covers_in_use!(),
                ")"
            )])
        } else {
            self.clear_rows(&["DELETE FROM thumbnails"])
        }
    }

    /// Deletes every stored folder preview and compacts the database. File
    /// thumbnails are kept. The images previews were built from go too
    /// unless `keep_folder_covers` says thumbnails may show them.
    /// Slow on a large cache: call off the UI thread.
    pub fn clear_folder_previews(
        &self,
        keep_folder_covers: bool,
    ) -> rusqlite::Result<ClearOutcome> {
        // Covers are looked up through the previews, so they go first.
        const COVERS: &str = concat!(
            "DELETE FROM thumbnails WHERE path IN (",
            covers_in_use!(),
            ")"
        );
        const PREVIEWS: [&str; 3] = [
            "DELETE FROM folder_preview_covers",
            "DELETE FROM folder_previews",
            "DELETE FROM folder_preview_variants",
        ];
        if keep_folder_covers {
            self.clear_rows(&PREVIEWS)
        } else {
            self.clear_rows(&[COVERS, PREVIEWS[0], PREVIEWS[1], PREVIEWS[2]])
        }
    }

    /// Runs `deletes`, then compacts the file, all on a connection of its own
    /// while every other cache write waits at the gate.
    pub(super) fn clear_rows(&self, deletes: &[&str]) -> rusqlite::Result<ClearOutcome> {
        // Ordinary writes and other clears wait at the gate until this ends.
        let gate = write_gate::exclusive();
        let outcome = self.clear_rows_exclusive(deletes);
        drop(gate);
        self.flush_deferred();
        outcome
    }

    fn clear_rows_exclusive(&self, deletes: &[&str]) -> rusqlite::Result<ClearOutcome> {
        let Some(path) = self.active_db_path.clone() else {
            // In-memory cache: there is no file to shrink. Nobody holds the
            // writer while the gate is exclusive.
            let mut db = self.writer.lock();
            delete_rows(&mut db, &[], deletes)?;
            let compaction = compact(&db);
            return Ok(ClearOutcome {
                freed_bytes: 0,
                space_reclaimed: compaction.vacuumed,
                vacuumed: compaction.vacuumed,
            });
        };
        // A connection of its own: cache instances that share this file all
        // wait at the gate, and the timeout covers connections outside it.
        let mut db = Connection::open(&path)?;
        db.busy_timeout(BUSY_TIMEOUT)?;
        let before = file_size_with_wal(&path);
        // Removals held back earlier run first, in the same transaction: the
        // deletes below decide from the remaining previews which covers stay.
        let held_back = self.held_back_removals();
        delete_rows(&mut db, &held_back, deletes)?;
        self.forget_held_back_removals(held_back.len());
        let compaction = compact(&db);
        Ok(ClearOutcome {
            freed_bytes: before.saturating_sub(file_size_with_wal(&path)),
            space_reclaimed: compaction.vacuumed && compaction.log_truncated,
            vacuumed: compaction.vacuumed,
        })
    }
}

fn delete_rows(
    db: &mut Connection,
    held_back: &[write_gate::DeferredWrite],
    deletes: &[&str],
) -> rusqlite::Result<()> {
    let tx = db.transaction()?;
    write_gate::apply_writes(&tx, held_back);
    for delete in deletes {
        tx.execute(delete, [])?;
    }
    tx.commit()
}

struct Compaction {
    vacuumed: bool,
    log_truncated: bool,
}

/// DELETE only marks pages free. VACUUM rewrites the file without them, but in
/// WAL mode it writes through the log, so the log must then be checkpointed
/// and truncated or it keeps a copy of the whole database on disk.
fn compact(db: &Connection) -> Compaction {
    if let Err(error) = db.execute("VACUUM", []) {
        log::warn!("[Cache] VACUUM after clear failed: {:?}", error);
        return Compaction {
            vacuumed: false,
            log_truncated: false,
        };
    }
    // Columns: busy flag, log frames, checkpointed frames. Busy means a reader
    // kept part of the log alive past the timeout.
    let log_truncated = match db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
        row.get::<_, i64>(0)
    }) {
        Ok(0) => true,
        Ok(_) => {
            log::warn!("[Cache] WAL checkpoint after clear stayed busy");
            false
        }
        Err(error) => {
            log::warn!("[Cache] WAL checkpoint after clear failed: {:?}", error);
            false
        }
    };
    Compaction {
        vacuumed: true,
        log_truncated,
    }
}

fn file_size_with_wal(database: &Path) -> u64 {
    let mut wal = database.as_os_str().to_owned();
    wal.push("-wal");
    [database.to_path_buf(), PathBuf::from(wal)]
        .iter()
        .filter_map(|path| std::fs::metadata(path).ok())
        .map(|metadata| metadata.len())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::folder_appearance::FolderAppearance;
    use crate::domain::folder_preview_validity::FolderPreviewRequests;
    use crate::infrastructure::disk_cache::{FolderPreviewPixels, FolderPreviewSource};
    use std::time::UNIX_EPOCH;

    fn count(cache: &ThumbnailDiskCache, table: &str) -> i64 {
        cache
            .writer
            .lock()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .expect("count rows")
    }

    fn put_thumbnail(cache: &ThumbnailDiskCache, path: &Path) {
        let pixels = [255u8, 0, 0, 255].repeat(64 * 64);
        cache
            .put(
                path,
                UNIX_EPOCH + Duration::from_secs(5),
                128,
                &pixels,
                64,
                64,
            )
            .expect("put thumbnail");
    }

    /// Stores a preview of `folder` built from `cover`, as the worker does.
    fn put_preview(cache: &ThumbnailDiskCache, folder: &Path, cover: &Path, bucket: u32) {
        let source = FolderPreviewSource::capture(folder, Some(cover)).expect("capture source");
        let mut requests = FolderPreviewRequests::default();
        let validity = requests.begin(folder);
        let pixels = [230u8, 210, 140, 255].repeat((bucket * bucket) as usize);
        cache.put_folder_preview_checked(
            folder,
            bucket,
            FolderPreviewPixels {
                rgba: &pixels,
                width: bucket,
                height: bucket,
            },
            FolderAppearance::Original,
            &source,
            &validity,
        );
    }

    /// 32 file thumbnails, plus one folder preview and the image it was built from.
    fn filled_cache(dir: &Path) -> ThumbnailDiskCache {
        let cache = ThumbnailDiskCache::new(dir.to_path_buf()).expect("create cache");
        for index in 0..32 {
            put_thumbnail(&cache, &dir.join(format!("photo{index}.jpg")));
        }
        let folder = dir.join("folder");
        std::fs::create_dir(&folder).expect("create folder");
        let cover = folder.join("cover.jpg");
        std::fs::write(&cover, b"cover").expect("write cover");
        put_thumbnail(&cache, &cover);
        put_preview(&cache, &folder, &cover, 16);
        assert_eq!(count(&cache, "folder_preview_variants"), 1);
        cache
    }

    fn cover(dir: &Path) -> PathBuf {
        dir.join("folder").join("cover.jpg")
    }

    #[test]
    fn clearing_thumbnails_keeps_folder_previews_and_truncates_the_log() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = filled_cache(dir.path());
        let outcome = cache.clear_thumbnails(true).expect("clear thumbnails");
        assert!(outcome.space_reclaimed);
        // Only the folder preview's cover image is left.
        assert_eq!(count(&cache, "thumbnails"), 1);
        assert!(cache.get_latest(&cover(dir.path())).is_some());
        assert_eq!(count(&cache, "folder_preview_variants"), 1);
        let wal = dir.path().join("thumbnails.db-wal");
        assert_eq!(std::fs::metadata(wal).map_or(0, |m| m.len()), 0);
    }

    #[test]
    fn clearing_folder_previews_keeps_thumbnails() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = filled_cache(dir.path());
        let outcome = cache
            .clear_folder_previews(false)
            .expect("clear folder previews");
        assert!(outcome.space_reclaimed);
        assert_eq!(count(&cache, "folder_preview_variants"), 0);
        assert_eq!(count(&cache, "folder_preview_covers"), 0);
        // Covers go with the previews; file thumbnails stay.
        assert_eq!(count(&cache, "thumbnails"), 32);
        assert!(cache.get_latest(&cover(dir.path())).is_none());
    }

    #[test]
    fn two_clears_at_once_both_succeed() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = filled_cache(dir.path());
        let (thumbnails, previews) = std::thread::scope(|scope| {
            let thumbnails = scope.spawn(|| cache.clear_thumbnails(true));
            let previews = scope.spawn(|| cache.clear_folder_previews(false));
            (
                thumbnails.join().expect("thumbnail clear thread"),
                previews.join().expect("preview clear thread"),
            )
        });
        assert!(thumbnails.expect("clear thumbnails").space_reclaimed);
        assert!(previews.expect("clear folder previews").space_reclaimed);
        assert_eq!(count(&cache, "thumbnails"), 0);
        assert_eq!(count(&cache, "folder_preview_variants"), 0);
    }

    #[test]
    fn clearing_does_not_hold_the_shared_writer() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = filled_cache(dir.path());
        let guard = cache.writer.lock();
        // Would deadlock if the clear took the shared writer lock.
        let outcome = std::thread::scope(|scope| {
            scope
                .spawn(|| cache.clear_thumbnails(true))
                .join()
                .expect("clear thread")
        });
        drop(guard);
        assert!(outcome.expect("clear thumbnails").space_reclaimed);
        assert_eq!(count(&cache, "thumbnails"), 1);
    }

    #[test]
    fn covers_go_with_thumbnails_when_folder_previews_no_longer_use_them() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = filled_cache(dir.path());
        cache.clear_thumbnails(false).expect("clear thumbnails");
        assert_eq!(count(&cache, "thumbnails"), 0);
    }

    #[test]
    fn covers_stay_with_folder_previews_cleared_while_thumbnails_show_them() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = filled_cache(dir.path());
        cache
            .clear_folder_previews(true)
            .expect("clear folder previews");
        assert_eq!(count(&cache, "folder_preview_variants"), 0);
        assert_eq!(count(&cache, "thumbnails"), 33);
    }

    #[test]
    fn a_cover_shown_again_as_a_file_thumbnail_stays_a_cover() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = filled_cache(dir.path());
        // The grid stores the same image as a file thumbnail later on.
        put_thumbnail(&cache, &cover(dir.path()));
        cache.clear_thumbnails(true).expect("clear thumbnails");
        assert!(cache.get_latest(&cover(dir.path())).is_some());
    }

    #[test]
    fn a_former_cover_goes_with_the_thumbnails() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = filled_cache(dir.path());
        let folder = dir.path().join("folder");
        let new_cover = folder.join("new.jpg");
        std::fs::write(&new_cover, b"new").expect("write new cover");
        put_thumbnail(&cache, &new_cover);
        put_preview(&cache, &folder, &new_cover, 32);
        cache.clear_thumbnails(true).expect("clear thumbnails");
        assert!(cache.get_latest(&new_cover).is_some());
        assert!(cache.get_latest(&cover(dir.path())).is_none());
    }

    #[test]
    fn the_cover_of_a_removed_preview_goes_with_the_thumbnails() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = filled_cache(dir.path());
        cache.remove_folder_preview_cache(&dir.path().join("folder"));
        cache.clear_thumbnails(true).expect("clear thumbnails");
        assert_eq!(count(&cache, "thumbnails"), 0);
    }

    #[test]
    fn garbage_collection_drops_the_cover_record_of_a_vanished_folder() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = filled_cache(dir.path());
        assert_eq!(count(&cache, "folder_preview_covers"), 1);
        std::fs::remove_dir_all(dir.path().join("folder")).expect("remove folder");
        cache.garbage_collect();
        assert_eq!(count(&cache, "folder_preview_variants"), 0);
        assert_eq!(count(&cache, "folder_preview_covers"), 0);
    }

    #[test]
    fn a_preview_is_stored_with_its_cover_record_or_not_at_all() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = filled_cache(dir.path());
        let folder = dir.path().join("folder");
        let new_cover = folder.join("new.jpg");
        std::fs::write(&new_cover, b"new").expect("write new cover");
        // Stands in for another app window holding the file.
        let other = Connection::open(cache.active_db_path.clone().expect("on disk"))
            .expect("open second connection");
        other
            .execute_batch("BEGIN IMMEDIATE")
            .expect("hold the write lock");
        put_preview(&cache, &folder, &new_cover, 32);
        other.execute_batch("ROLLBACK").expect("release the lock");

        assert_eq!(count(&cache, "folder_preview_variants"), 1);
        let recorded: String = cache
            .writer
            .lock()
            .query_row("SELECT cover_path FROM folder_preview_covers", [], |row| {
                row.get(0)
            })
            .expect("cover record");
        assert_eq!(recorded, cover(dir.path()).to_string_lossy());
    }

    #[test]
    fn a_held_back_removal_is_applied_before_the_clear_picks_covers() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = filled_cache(dir.path());
        let folder = dir.path().join("folder");
        // Another app window holds the file, so the removal is held back.
        let other = Connection::open(cache.active_db_path.clone().expect("on disk"))
            .expect("open second connection");
        other
            .execute_batch("BEGIN IMMEDIATE")
            .expect("hold the write lock");
        cache.remove_folder_preview_cache(&folder);
        other.execute_batch("ROLLBACK").expect("release the lock");
        assert!(cache.folder_preview_removal_pending(&folder));

        cache.clear_thumbnails(true).expect("clear thumbnails");
        // The removed preview no longer keeps its cover.
        assert_eq!(count(&cache, "thumbnails"), 0);
        assert!(!cache.folder_preview_removal_pending(&folder));
    }
}
