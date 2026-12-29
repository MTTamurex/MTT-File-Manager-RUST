use super::{ThumbnailDiskCache, FOLDER_PREVIEW_CACHE_FORMAT_VERSION, FOLDER_PREVIEW_WEBP_QUALITY};
use crate::domain::folder_appearance::{FolderAppearance, FolderPreviewVariant};
use crate::infrastructure::folder_compose::resize_rgba;
use rusqlite::params;
use std::path::Path;

mod freshness;
mod snapshot;
pub(crate) use snapshot::FolderPreviewSnapshot;
#[cfg(test)]
mod performance_tests;
mod variants;
mod writer;
pub use freshness::FolderPreviewSource;
pub(super) use variants::initialize_variant_table;
pub use writer::FolderPreviewPixels;

fn resize_rgba_to_width(
    rgba_data: Vec<u8>,
    width: u32,
    height: u32,
    target_width: u32,
) -> Option<(Vec<u8>, u32, u32)> {
    if width == 0 || height == 0 || target_width == 0 {
        return None;
    }

    if width <= target_width {
        return Some((rgba_data, width, height));
    }

    let expected_len = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if rgba_data.len() != expected_len {
        return None;
    }

    let scale = f64::from(target_width) / f64::from(width);
    let target_height = ((f64::from(height) * scale).round() as u32).max(1);
    let resized = resize_rgba(
        &rgba_data,
        [width, height],
        [target_width, target_height],
        target_height,
    )?;
    Some((resized.into_raw(), target_width, target_height))
}

impl ThumbnailDiskCache {
    /// Retrieves a cached folder preview (Shell sandwich icon) from SQLite.
    /// Returns decoded straight-alpha RGBA data, plus the cache timestamp.
    /// The `created_at` (Unix seconds) allows callers to detect stale entries
    /// by comparing against the folder's last-write time.
    /// [READER]
    pub fn get_folder_preview_cache(
        &self,
        folder_path: &Path,
        bucket_size: u32,
    ) -> Option<(Vec<u8>, u32, u32, i64)> {
        self.get_folder_preview_for_appearance(folder_path, bucket_size, FolderAppearance::Original)
    }

    pub fn get_folder_preview_for_appearance(
        &self,
        folder_path: &Path,
        bucket_size: u32,
        appearance: impl Into<FolderPreviewVariant>,
    ) -> Option<(Vec<u8>, u32, u32, i64)> {
        self.get_folder_preview_snapshot(folder_path, bucket_size, appearance.into(), None)
            .map(FolderPreviewSnapshot::into_pixels)
    }

    /// Cache-first display only. Source validation must run on a separate queue.
    pub(crate) fn get_folder_preview_snapshot(
        &self,
        folder_path: &Path,
        bucket_size: u32,
        appearance: FolderPreviewVariant,
        expected_cover: Option<&Path>,
    ) -> Option<FolderPreviewSnapshot> {
        self.get_folder_preview_inner(folder_path, bucket_size, appearance, expected_cover, None)
    }

    pub fn get_folder_preview_for_source(
        &self,
        folder_path: &Path,
        bucket_size: u32,
        appearance: impl Into<FolderPreviewVariant>,
        source: &FolderPreviewSource,
    ) -> Option<(Vec<u8>, u32, u32, i64)> {
        let preview = self.get_folder_preview_inner(
            folder_path,
            bucket_size,
            appearance.into(),
            source.cover(),
            Some(source),
        )?;
        // Validate after the read/decode, not before it: the source may change
        // while waiting for SQLite or decoding. Callers need no second check.
        source.is_current().then(|| preview.into_pixels())
    }

    fn get_folder_preview_inner(
        &self,
        folder_path: &Path,
        bucket_size: u32,
        appearance: FolderPreviewVariant,
        expected_cover: Option<&Path>,
        source: Option<&FolderPreviewSource>,
    ) -> Option<FolderPreviewSnapshot> {
        if self.folder_preview_removal_pending(folder_path) {
            return None;
        }
        let (
            webp_data,
            db_width,
            _db_height,
            cached_bucket,
            created_at,
            format_version,
            fingerprint,
            cover_hash,
            stored_cover,
        ) = {
            // Only copy the row under the shared reader lock. WebP decoding
            // and resizing must run after both statement and guard are dropped,
            // just like file thumbnails, or all preview workers serialize here.
            let db = self.reader.lock();
            let mut stmt = db
                .prepare_cached(
                    "SELECT CASE WHEN v.cover_hash IS c.cover_hash
                                      AND (?3 IS NULL OR c.cover_path = ?3) THEN v.data END,
                            v.width, v.height, v.bucket_size, v.created_at, v.format_version,
                            v.source_fingerprint, v.cover_hash,
                            CASE WHEN ?3 IS NULL THEN c.cover_path END
                     FROM folder_preview_variants v
                     LEFT JOIN folder_preview_covers c USING (folder_path)
                     WHERE v.folder_path = ?1 AND v.format_version = ?2
                     UNION ALL
                     SELECT data, width, height, bucket_size, created_at, format_version, NULL, NULL, NULL
                     FROM folder_previews WHERE folder_path = ?1 AND format_version = ?2
                                           AND ?3 IS NULL
                     LIMIT 1",
                )
                .ok()?;
            stmt.query_row(
                params![
                    folder_path.to_string_lossy(),
                    appearance.cache_version(FOLDER_PREVIEW_CACHE_FORMAT_VERSION),
                    expected_cover.map(Path::to_string_lossy),
                ],
                |row| {
                    Ok((
                        row.get::<_, Option<Vec<u8>>>(0)?,
                        row.get::<_, i64>(1)? as u32,
                        row.get::<_, i64>(2)? as u32,
                        row.get::<_, i64>(3)? as u32,
                        row.get::<_, i64>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, Option<String>>(6)?,
                        row.get::<_, Option<[u8; 32]>>(7)?,
                        row.get::<_, Option<String>>(8)?
                            .map(std::path::PathBuf::from),
                    ))
                },
            )
            .ok()?
        };

        if format_version != appearance.cache_version(FOLDER_PREVIEW_CACHE_FORMAT_VERSION) {
            return None;
        }
        // A changed thumbnail or cover path returns NULL before copying the
        // blob. Legacy artwork without cover identity can only serve unhinted reads.
        let webp_data = webp_data?;
        if expected_cover
            .or(stored_cover.as_deref())
            .is_some_and(|cover| self.ts_thumbnail_is_stale(cover))
        {
            return None;
        }
        if source.is_some_and(|source| {
            fingerprint.as_deref() != Some(source.fingerprint())
                || (source.cover_hash.is_some() && source.cover_hash != cover_hash)
        }) {
            return None;
        }

        if cached_bucket < bucket_size && db_width < bucket_size {
            return None;
        }

        // Validate WebP container header before passing to decoder.
        // This catches obvious corruption/tampering before the codec processes
        // the data, reducing attack surface against WebP decoder vulnerabilities.
        if webp_data.len() < 12 || &webp_data[0..4] != b"RIFF" || &webp_data[8..12] != b"WEBP" {
            log::warn!(
                "[FOLDER PREVIEW CACHE] Invalid WebP header for {:?} ({} bytes)",
                folder_path.file_name(),
                webp_data.len()
            );
            return None;
        }

        // Decode WebP back to RGBA
        let decoder = webp::Decoder::new(&webp_data);
        let decoded = match decoder.decode() {
            Some(img) => img,
            None => {
                log::warn!(
                    "[FOLDER PREVIEW CACHE] WebP decode failed for {:?} ({} bytes)",
                    folder_path.file_name(),
                    webp_data.len()
                );
                return None;
            }
        };
        let (w, h) = (decoded.width(), decoded.height());
        if w < bucket_size {
            return None;
        }

        let rgba = decoded.to_image().into_rgba8();
        drop(decoded);
        let (rgba_data, w, h) = resize_rgba_to_width(rgba.into_raw(), w, h, bucket_size)?;
        let stored_cover = stored_cover.filter(|cover| cover.parent() == Some(folder_path));
        if let Some(cover) = expected_cover.or(stored_cover.as_deref()) {
            self.cover_changes
                .lock()
                .observe_cached_cover(folder_path, cover, cover_hash);
        }
        Some(FolderPreviewSnapshot {
            pixels: rgba_data,
            width: w,
            height: h,
            created_at,
            fingerprint,
            cover_hash,
            stored_cover,
        })
    }

    /// Removes a cached folder preview.
    /// Never waits for a running clear: the removal is then applied after it.
    /// [WRITER]
    pub fn remove_folder_preview_cache(&self, folder_path: &Path) {
        self.write_or_defer(super::write_gate::DeferredWrite::RemoveFolderPreview(
            folder_path.to_path_buf(),
        ));
    }

    pub(super) fn delete_folder_preview_rows(db: &rusqlite::Connection, folder_path: &Path) {
        let _ = db.execute(
            "DELETE FROM folder_previews WHERE folder_path = ?",
            [folder_path.to_string_lossy()],
        );
        let _ = db.execute(
            "DELETE FROM folder_preview_variants WHERE folder_path = ?",
            [folder_path.to_string_lossy()],
        );
        let _ = db.execute(
            "DELETE FROM folder_preview_covers WHERE folder_path = ?",
            [folder_path.to_string_lossy()],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn rgba(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..(width * height) {
            out.extend_from_slice(&color);
        }
        out
    }

    #[test]
    fn get_folder_preview_cache_reuses_larger_bucket() {
        let dir = tempdir().expect("create temp dir");
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).expect("create cache");
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).expect("create folder");

        cache.put_folder_preview_cache(&folder, 512, &rgba(512, 512, [255, 0, 0, 255]), 512, 512);

        let (data, width, height, _) = cache
            .get_folder_preview_cache(&folder, 128)
            .expect("larger cached preview should satisfy smaller request");

        assert_eq!(width, 128);
        assert_eq!(height, 128);
        assert_eq!(data.len(), 128 * 128 * 4);
    }

    #[test]
    fn put_folder_preview_cache_does_not_replace_fresh_larger_bucket() {
        let dir = tempdir().expect("create temp dir");
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).expect("create cache");
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).expect("create folder");

        cache.put_folder_preview_cache(&folder, 512, &rgba(512, 512, [255, 0, 0, 255]), 512, 512);
        cache.put_folder_preview_cache(&folder, 128, &rgba(128, 128, [0, 255, 0, 255]), 128, 128);

        let (_, width, height, _) = cache
            .get_folder_preview_cache(&folder, 512)
            .expect("fresh larger cached preview should be preserved");

        assert_eq!(width, 512);
        assert_eq!(height, 512);
    }

    #[test]
    fn get_folder_preview_cache_ignores_legacy_format_entries() {
        let dir = tempdir().expect("create temp dir");
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).expect("create cache");
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).expect("create folder");

        {
            let db = cache.writer.lock();
            db.execute(
                "INSERT INTO folder_previews (folder_path, data, width, height, bucket_size, created_at)
                 VALUES (?, ?, ?, ?, ?, ?)",
                rusqlite::params![
                    folder.to_string_lossy().to_string(),
                    b"legacy-lossy-webp".to_vec(),
                    512i64,
                    512i64,
                    512i64,
                    1i64
                ],
            )
            .expect("insert legacy entry");
        }

        assert!(cache.get_folder_preview_cache(&folder, 512).is_none());

        cache.put_folder_preview_cache(&folder, 128, &rgba(128, 128, [0, 255, 0, 128]), 128, 128);

        let (_, width, height, _) = cache
            .get_folder_preview_cache(&folder, 128)
            .expect("new-format entry should replace legacy cache");

        assert_eq!(width, 128);
        assert_eq!(height, 128);
    }

    #[test]
    fn put_folder_preview_cache_preserves_partial_alpha_pixels() {
        let dir = tempdir().expect("create temp dir");
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).expect("create cache");
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).expect("create folder");

        let mut original = Vec::with_capacity(16 * 16 * 4);
        for y in 0..16u8 {
            for x in 0..16u8 {
                original.extend_from_slice(&[
                    x.wrapping_mul(13),
                    y.wrapping_mul(17),
                    x.wrapping_add(y).wrapping_mul(7),
                    ((x as u16 * 11 + y as u16 * 19) % 254 + 1) as u8,
                ]);
            }
        }

        cache.put_folder_preview_cache(&folder, 16, &original, 16, 16);

        let (decoded, width, height, _) = cache
            .get_folder_preview_cache(&folder, 16)
            .expect("folder preview cache should decode");

        assert_eq!(width, 16);
        assert_eq!(height, 16);
        // Previews are stored as lossy WebP (q90): RGB shifts slightly, while
        // alpha is compressed losslessly and must round-trip exactly.
        for (decoded_px, original_px) in decoded
            .as_chunks::<4>()
            .0
            .iter()
            .zip(original.as_chunks::<4>().0)
        {
            assert_eq!(
                decoded_px[3], original_px[3],
                "alpha channel must round-trip exactly"
            );
            for channel in 0..3 {
                let delta = i32::from(decoded_px[channel]) - i32::from(original_px[channel]);
                assert!(
                    delta.abs() <= 32,
                    "RGB channel {channel} drifted by {delta}: {} vs {}",
                    decoded_px[channel],
                    original_px[channel]
                );
            }
        }
    }
}
