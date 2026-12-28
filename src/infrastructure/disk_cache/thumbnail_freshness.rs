use super::{ThumbnailCacheEntry, ThumbnailDiskCache};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Preserve dates before 1970 as well as the existing positive nanosecond keys.
pub(super) fn modified_nanos(time: SystemTime) -> i128 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(elapsed) => elapsed.as_nanos() as i128,
        Err(before) => -(before.duration().as_nanos() as i128),
    }
}

/// Collected during the existing metadata read. A replacement can keep the
/// previous file's last-write time, even at nanosecond precision.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ThumbnailSource {
    pub(super) modified: SystemTime,
    pub(super) size: Option<u64>,
    pub(super) created: Option<SystemTime>,
}

impl ThumbnailSource {
    pub(crate) fn from_metadata(metadata: &std::fs::Metadata, modified: SystemTime) -> Self {
        Self {
            modified,
            size: Some(metadata.len()),
            created: metadata.created().ok(),
        }
    }

    pub(super) fn created_nanos(self) -> Option<String> {
        self.created.map(|time| modified_nanos(time).to_string())
    }
}

impl From<SystemTime> for ThumbnailSource {
    fn from(modified: SystemTime) -> Self {
        Self {
            modified,
            size: None,
            created: None,
        }
    }
}

impl ThumbnailDiskCache {
    pub(super) fn thumbnail_invalidated(&self, path: &Path) -> bool {
        self.thumbnail_removal_pending(path) || self.ts_thumbnail_is_stale(path)
    }

    /// Folder covers must not reuse an image edited within the same timestamp second.
    pub fn get_folder_cover_thumbnail(
        &self,
        path: &Path,
        modified: SystemTime,
    ) -> Option<ThumbnailCacheEntry> {
        self.get_thumbnail_for_source(path, modified.into())
    }

    pub(crate) fn get_thumbnail_for_source(
        &self,
        path: &Path,
        source: ThumbnailSource,
    ) -> Option<ThumbnailCacheEntry> {
        if self.thumbnail_invalidated(path) {
            return None;
        }
        let seconds = source
            .modified
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        // Older cache entries only carry the modification time.
        self.reader
            .lock()
            .prepare_cached(
                "SELECT data, width, height, requested_size, modified_at FROM thumbnails
                 WHERE id = ?1 AND modified_at = ?2 AND modified_nanos = ?3
                   AND (?4 IS NULL OR source_size IS NULL OR source_size = ?4)
                   AND (?5 IS NULL OR source_created_nanos IS NULL OR source_created_nanos = ?5)",
            )
            .ok()?
            .query_row(
                rusqlite::params![
                    Self::hash_path(path),
                    seconds as i64,
                    modified_nanos(source.modified).to_string(),
                    source.size,
                    source.created_nanos(),
                ],
                |row| {
                    Ok(ThumbnailCacheEntry {
                        data: row.get(0)?,
                        width: row.get::<_, i64>(1)? as u32,
                        height: row.get::<_, i64>(2)? as u32,
                        requested_size: row.get::<_, i64>(3)? as u32,
                        modified_at: row.get::<_, i64>(4)? as u64,
                    })
                },
            )
            .ok()
    }
}

#[test]
fn folder_cover_thumbnail_rejects_replacements_with_only_a_new_creation_date() {
    use std::time::Duration;

    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let path = Path::new("folder/cover.jpg");
    let source = ThumbnailSource {
        modified: UNIX_EPOCH + Duration::from_secs(60),
        size: Some(1024),
        created: Some(UNIX_EPOCH - Duration::from_millis(100)),
    };
    cache
        .put_versioned(path, source, 512, &[255; 16], [2, 2], None)
        .unwrap();
    assert!(cache.get_thumbnail_for_source(path, source).is_some());
    let newer = ThumbnailSource {
        created: Some(UNIX_EPOCH + Duration::from_millis(100)),
        ..source
    };
    assert!(cache.get_thumbnail_for_source(path, newer).is_none());
}
