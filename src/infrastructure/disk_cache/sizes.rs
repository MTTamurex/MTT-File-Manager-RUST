//! Count encoded images where they are stored, independently of which
//! previews are enabled. Shared covers are stored once, as thumbnails.

use super::ThumbnailDiskCache;
use rusqlite::{Connection, OpenFlags};

impl ThumbnailDiskCache {
    pub(crate) fn thumbnail_cache_bytes(&self) -> rusqlite::Result<u64> {
        self.image_bytes("SELECT COALESCE(SUM(length(data)), 0) FROM thumbnails")
    }

    pub(crate) fn folder_preview_cache_bytes(&self) -> rusqlite::Result<u64> {
        self.image_bytes(
            "SELECT (SELECT COALESCE(SUM(length(data)), 0) FROM folder_previews)
                  + (SELECT COALESCE(SUM(length(data)), 0) FROM folder_preview_variants)",
        )
    }

    // A full scan must not occupy the reader used by preview workers.
    fn image_bytes(&self, sql: &str) -> rusqlite::Result<u64> {
        let measure = |db: &Connection| db.query_row(sql, [], |row| row.get(0));
        match &self.active_db_path {
            Some(path) => measure(&Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?),
            None => measure(&self.reader.lock()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn using_a_thumbnail_as_a_cover_does_not_change_either_size() -> rusqlite::Result<()> {
        let dir = tempfile::tempdir().expect("create temp dir");
        let cache = ThumbnailDiskCache::new(dir.path().to_owned())?;
        assert!(cache.is_on_primary_path());
        assert_eq!(cache.thumbnail_cache_bytes()?, 0);
        assert_eq!(cache.folder_preview_cache_bytes()?, 0);

        cache.writer.lock().execute_batch(
            "INSERT INTO thumbnails (id, path, data) VALUES
                 ('1', NULL, zeroblob(2)),
                 ('2', 'file.jpg', zeroblob(3)),
                 ('3', 'cover.jpg', zeroblob(5));
             INSERT INTO folder_previews (folder_path, data, width, height, created_at)
                 VALUES ('legacy', zeroblob(11), 1, 1, 0);
             INSERT INTO folder_preview_variants
                 (folder_path, data, width, height, format_version, created_at) VALUES
                 ('folder', zeroblob(13), 1, 1, 1, 0),
                 ('folder', zeroblob(17), 1, 1, 2, 0);",
        )?;

        assert_eq!(cache.thumbnail_cache_bytes()?, 2 + 3 + 5);
        assert_eq!(cache.folder_preview_cache_bytes()?, 11 + 13 + 17);

        cache.writer.lock().execute(
            "INSERT INTO folder_preview_covers (folder_path, cover_path) VALUES ('folder', 'cover.jpg')",
            [],
        )?;
        assert_eq!(cache.thumbnail_cache_bytes()?, 2 + 3 + 5);
        assert_eq!(cache.folder_preview_cache_bytes()?, 11 + 13 + 17);
        Ok(())
    }
}
