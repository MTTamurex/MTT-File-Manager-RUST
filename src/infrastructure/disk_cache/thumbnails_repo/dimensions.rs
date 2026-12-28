use super::ThumbnailDiskCache;
use crate::domain::file_entry::FileVersion;
use crate::domain::thumbnail::MAX_THUMBNAIL_SIDE;
use rusqlite::params;
use std::path::PathBuf;

impl ThumbnailDiskCache {
    /// Read only the dimensions of matching thumbnails. Small batches release
    /// the shared reader regularly for workers loading visible pixels.
    pub(crate) fn thumbnail_dimensions(
        &self,
        files: &[(PathBuf, FileVersion)],
    ) -> Vec<Option<[u32; 2]>> {
        let mut dimensions = Vec::with_capacity(files.len());
        for chunk in files.chunks(16) {
            let ids: Vec<_> = chunk
                .iter()
                .map(|(path, _)| Self::hash_path(path))
                .collect();
            let db = self.reader.lock();
            let Ok(mut query) = db.prepare_cached(
                "SELECT width, height, source_created_nanos FROM thumbnails
                 WHERE id = ?1 AND modified_at = ?2
                   AND (source_size IS NULL OR source_size = ?3)
                   AND width BETWEEN 1 AND ?4 AND height BETWEEN 1 AND ?4",
            ) else {
                dimensions.resize(dimensions.len() + chunk.len(), None);
                continue;
            };
            for (id, (_, version)) in ids.iter().zip(chunk) {
                let size = query.query_row(
                    params![id, version.modified, version.size, MAX_THUMBNAIL_SIDE],
                    |row| {
                        if let (Some(created), Some(nanos)) =
                            (version.created, row.get::<_, Option<String>>(2)?)
                        {
                            if nanos.parse::<u128>().ok().map(|n| n / 1_000_000_000)
                                != Some(created as u128)
                            {
                                return Ok(None);
                            }
                        }
                        Ok(Some([row.get(0)?, row.get(1)?]))
                    },
                );
                dimensions.push(size.ok().flatten());
            }
        }
        for ((path, _), size) in files.iter().zip(&mut dimensions) {
            if size.is_some() && self.thumbnail_invalidated(path) {
                *size = None;
            }
        }
        dimensions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::disk_cache::ThumbnailSource;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn dimensions_require_a_current_source_and_preserve_request_order() {
        let cache = ThumbnailDiskCache::new_in_memory().unwrap();
        let path = PathBuf::from("clip.ts");
        let source = ThumbnailSource {
            modified: UNIX_EPOCH + Duration::from_millis(10_125),
            size: Some(123),
            created: Some(UNIX_EPOCH + Duration::from_millis(7_456)),
        };
        cache
            .put_versioned(&path, source, 128, &[255; 48], [4, 3], None)
            .unwrap();
        let version = FileVersion {
            modified: 10,
            size: 123,
            created: Some(7),
        };
        let mut files = vec![(path.clone(), version); 18];
        files[0].0 = "missing.jpg".into();
        files[1].1.modified += 1;
        files[2].1.size += 1;
        files[3].1.created = Some(8);
        files[4].1.created = None;
        let sizes = cache.thumbnail_dimensions(&files);
        assert_eq!(sizes.len(), files.len());
        assert_eq!(sizes[..4], [None; 4]);
        assert!(sizes[4..].iter().all(|size| *size == Some([4, 3])));

        cache.invalidate_ts_thumbnail(&path);
        assert_eq!(cache.thumbnail_dimensions(&files[17..]), [None]);
    }
}
