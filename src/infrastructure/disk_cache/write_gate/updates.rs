use super::{apply_writes, has_pending, ThumbnailDiskCache, WriteGuard, DEFERRED};
use rusqlite::{Transaction, TransactionBehavior};

impl ThumbnailDiskCache {
    /// The guard's zero-wait flush can fail just before another window releases
    /// SQLite. A later insert must never overtake those pending removals.
    pub(in crate::infrastructure::disk_cache) fn begin_update<'a>(
        &self,
        db: &'a mut WriteGuard<'_>,
    ) -> rusqlite::Result<Transaction<'a>> {
        if let Some(file) = self.active_db_path.as_deref().filter(|f| has_pending(f)) {
            // Wait for SQLite before locking the queue. Other windows can
            // enqueue invalidations and readers can still check pending paths.
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut deferred = DEFERRED.lock();
            let writes = deferred
                .iter()
                .filter_map(|(db, write)| (db == file).then_some(write));
            apply_writes(&tx, writes);
            tx.commit()?;
            deferred.retain(|(db, _)| db != file);
        }
        db.transaction_with_behavior(TransactionBehavior::Immediate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use std::time::UNIX_EPOCH;

    #[test]
    fn folder_preview_deferred_removal_cannot_erase_a_later_thumbnail() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ThumbnailDiskCache::new(dir.path().to_owned()).unwrap();
        let folder = dir.path().join("folder");
        let cover = folder.join("cover.jpg");
        let sibling = folder.join("other.jpg");
        for path in [&cover, &sibling] {
            cache.put(path, UNIX_EPOCH, 128, &[255; 16], 2, 2).unwrap();
        }

        let other = Connection::open(cache.primary_database_path()).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        cache.remove_cache_for_path(&folder);
        let mut db = cache.write_lock();
        assert!(cache.thumbnail_removal_pending(&cover));
        // Release the external write lock between the opportunistic flush
        // and the replacement's transaction, without depending on timers.
        other.execute_batch("ROLLBACK").unwrap();
        let tx = cache.begin_update(&mut db).unwrap();
        tx.execute(
            "INSERT OR REPLACE INTO thumbnails (id, path, modified_at, data, width, height, requested_size)
             VALUES (?1, ?2, 42, x'01', 2, 2, 128)",
            rusqlite::params![ThumbnailDiskCache::hash_path(&cover), cover.to_string_lossy()],
        )
        .unwrap();
        tx.commit().unwrap();
        drop(db);
        cache.flush_deferred();
        assert_eq!(cache.get_latest(&cover).unwrap().modified_at, 42);
        assert!(cache.get_latest(&sibling).is_none());
    }
}
