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
        self.write_or_defer(DeferredWrite::RemovePath(path.to_path_buf()));
    }

    /// Deletes the rows of `path` and of everything below it. Runs inside the
    /// caller's transaction; a failed statement leaves the others to run.
    pub(super) fn delete_path_rows(db: &Connection, path: &Path) {
        let path_str = normalize_cache_path(path);
        let pattern = format!("{}\\%", escape_like(path_str.trim_end_matches('\\')));

        let _ = db.execute("DELETE FROM thumbnails WHERE path = ?", [&path_str]);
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
                [&path_str],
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

    /// Rename a thumbnail cache entry from `old_path` to `new_path`.
    /// This preserves the cached thumbnail when a file is renamed, avoiding
    /// re-extraction on the next scroll-in.  Only the `thumbnails` table is
    /// updated; folder-preview entries are not affected (they are keyed on the
    /// folder path, not individual files).
    /// [WRITER]
    pub fn rename_cache_entry(&self, old_path: &Path, new_path: &Path) {
        let old_id = Self::hash_path(old_path);
        let new_id = Self::hash_path(new_path);
        let new_path_str = normalize_cache_path(new_path);

        let db = self.write_lock();
        // If a stale entry already exists under new_id (e.g. from a
        // previous run with the same name), remove it first to avoid a
        // UNIQUE constraint violation.
        let _ = db.execute("DELETE FROM thumbnails WHERE id = ?", [&new_id]);
        let updated = db
            .execute(
                "UPDATE thumbnails SET id = ?, path = ? WHERE id = ?",
                rusqlite::params![new_id, new_path_str, old_id],
            )
            .unwrap_or(0);
        if updated > 0 {
            log::debug!(
                "[Cache] Renamed disk cache entry {:?} -> {:?}",
                old_path.file_name().unwrap_or_default(),
                new_path.file_name().unwrap_or_default()
            );
        }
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
