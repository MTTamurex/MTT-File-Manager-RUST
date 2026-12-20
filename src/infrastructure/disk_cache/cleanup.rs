use super::write_gate::DeferredWrite;
use super::ThumbnailDiskCache;
use rusqlite::Connection;
use std::path::Path;

/// `%` and `_` in a folder name must match only themselves in LIKE.
fn escape_like(text: &str) -> String {
    text.replace('|', "||")
        .replace('%', "|%")
        .replace('_', "|_")
}

pub(super) fn normalize_cache_path(path: &Path) -> String {
    let path_str = path.to_string_lossy();
    path_str
        .strip_prefix(r"\\?\")
        .unwrap_or(&path_str)
        .to_string()
}

impl ThumbnailDiskCache {
    /// Remove cache entries for a specific path (file or folder).
    /// Never waits for a running clear: the removal is then applied after it.
    /// [WRITER]
    pub fn remove_cache_for_path(&self, path: &Path) {
        // A manual regeneration must not pick up an older extraction still
        // waiting on WebP compression or the asynchronous writer queue.
        self.cover_changes.lock().cancel_extractions_under(path);
        self.write_or_defer(DeferredWrite::RemovePath(path.to_path_buf()));
    }

    /// Deletes the rows of `path` and of everything below it. Runs inside the
    /// caller's transaction; a failed statement leaves the others to run.
    pub(super) fn delete_path_rows(db: &Connection, path: &Path) {
        // Writers store the original spelling. Older renamed entries can
        // also use the spelling without the Windows verbatim prefix.
        let original = path.to_string_lossy();
        Self::delete_stored_path(db, &original);
        if let Some(normalized) = original.strip_prefix(r"\\?\") {
            Self::delete_stored_path(db, normalized);
        }
    }

    fn delete_stored_path(db: &Connection, path_str: &str) {
        let pattern = format!("{}\\%", escape_like(path_str.trim_end_matches('\\')));

        let _ = db.execute("DELETE FROM thumbnails WHERE path = ?", [path_str]);
        let deleted = db
            .execute(
                "DELETE FROM thumbnails WHERE path LIKE ? ESCAPE '|'",
                [&pattern],
            )
            .unwrap_or(0);
        for table in [
            "folder_previews",
            "folder_preview_variants",
            "folder_preview_covers",
        ] {
            let _ = db.execute(
                &format!("DELETE FROM {table} WHERE folder_path = ?"),
                [path_str],
            );
            let _ = db.execute(
                &format!("DELETE FROM {table} WHERE folder_path LIKE ? ESCAPE '|'"),
                [&pattern],
            );
        }

        // Log cleanup (VACUUM is not called here to avoid UI thread blocking;
        // it runs during garbage_collect() which is called at controlled times)
        if deleted > 0 {
            log::debug!("[Cache] Cleaned {} entries for: {}", deleted, path_str);
        }
    }

    /// Replacing a file at an existing cover path also replaces the pixels
    /// used by that folder, even if both files have identical timestamps.
    pub fn rename_cache_entry(&self, old_path: &Path, new_path: &Path) {
        if old_path == new_path {
            return;
        }
        self.cover_changes.lock().cancel_extractions_under(old_path);
        if let Err(error) = self.try_rename_thumbnail(old_path, new_path) {
            log::debug!("[Cache] Thumbnail rename failed: {error}");
        }
    }

    fn try_rename_thumbnail(&self, old: &Path, new: &Path) -> rusqlite::Result<()> {
        let mut db = self.write_lock();
        let tx = self.begin_update(&mut db)?;
        let new_id = Self::hash_path(new);
        // A stale destination must also be retired if the source was uncached.
        tx.execute("DELETE FROM thumbnails WHERE id = ?", [&new_id])?;
        let updated = tx.execute(
            "UPDATE thumbnails SET id = ?, path = ? WHERE id = ?",
            rusqlite::params![new_id, new.to_string_lossy(), Self::hash_path(old)],
        )?;
        let stored = Self::has_stored_cover(&tx, new)?;
        let hash = if updated > 0 && (stored || self.cover_changes.lock().tracks_cover(new)) {
            Self::stored_thumbnail_hash(&tx, new)?
        } else {
            None
        };
        let changed = if stored {
            Self::update_cover_version(&tx, new, hash.as_ref())?
        } else {
            Vec::new()
        };
        tx.commit()?;
        let mut changes = self.cover_changes.lock();
        // The first extraction for the previous occupant may still be
        // encoding. Its absence from both tables does not make it valid.
        changes.cancel_extractions_under(new);
        if updated > 0 {
            changes.record(changed, new, hash, None);
        } else {
            // A temporary placeholder can predate both SQLite rows. Wake it
            // now and keep it subscribed until real pixels are committed.
            changes.notify_dependents(changed, new, None);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    #[test]
    fn removing_a_folder_keeps_folders_its_name_would_match_as_a_pattern() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).expect("create cache");
        let pixels = [255u8, 0, 0, 255].repeat(4);
        let removed = dir.path().join("a_b").join("x.jpg");
        let sibling = dir.path().join("aXb").join("x.jpg");
        for path in [&removed, &sibling] {
            cache
                .put(path, UNIX_EPOCH, 128, &pixels, 2, 2)
                .expect("put thumbnail");
        }
        cache.remove_cache_for_path(&dir.path().join("a_b"));
        cache.flush_deferred();
        assert!(cache.get_latest(&removed).is_none());
        assert!(cache.get_latest(&sibling).is_some());
    }
}
