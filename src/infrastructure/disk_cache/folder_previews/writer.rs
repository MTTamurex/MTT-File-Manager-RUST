use super::{
    FolderPreviewSource, ThumbnailDiskCache, FOLDER_PREVIEW_CACHE_FORMAT_VERSION,
    FOLDER_PREVIEW_WEBP_QUALITY,
};
use crate::domain::folder_appearance::{FolderAppearance, FolderPreviewVariant};
use crate::domain::folder_preview_validity::FolderPreviewValidity;
use rusqlite::params;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Borrowed preview pixels and their dimensions; writing never copies the input buffer.
#[derive(Clone, Copy)]
pub struct FolderPreviewPixels<'a> {
    pub rgba: &'a [u8],
    pub width: u32,
    pub height: u32,
}

impl FolderPreviewPixels<'_> {
    fn encode(self) -> Option<webp::WebPMemory> {
        // Composition waits for the checked write. Spend less time searching
        // for a smaller bitstream while keeping q90 and lossless transparency.
        let mut config = webp::WebPConfig::new().ok()?;
        config.quality = FOLDER_PREVIEW_WEBP_QUALITY;
        config.method = 0;
        webp::Encoder::from_rgba(self.rgba, self.width, self.height)
            .encode_advanced(&config)
            .ok()
    }
}

fn preserves_larger_variant(
    db: &rusqlite::Connection,
    path: &Path,
    version: i64,
    bucket: u32,
    fingerprint: Option<&str>,
    cover_hash: Option<&[u8; 32]>,
) -> bool {
    let existing: Option<(u32, Option<String>)> = db
        .query_row(
            "SELECT MAX(v.width, v.bucket_size), v.source_fingerprint
             FROM folder_preview_variants v LEFT JOIN folder_preview_covers c USING (folder_path)
             WHERE v.folder_path = ? AND v.format_version = ? AND v.cover_hash IS ?
               AND v.cover_hash IS c.cover_hash",
            params![path.to_string_lossy(), version, cover_hash],
            |row| Ok((row.get::<_, i64>(0)? as u32, row.get(1)?)),
        )
        .ok();
    existing
        .is_some_and(|(capacity, stored)| capacity >= bucket && stored.as_deref() == fingerprint)
}

impl ThumbnailDiskCache {
    pub fn put_folder_preview_cache(
        &self,
        path: &Path,
        bucket: u32,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> bool {
        self.put_folder_preview_for_appearance(
            path,
            bucket,
            rgba,
            width,
            height,
            FolderAppearance::Original,
        )
    }

    pub fn put_folder_preview_for_appearance(
        &self,
        path: &Path,
        bucket: u32,
        rgba: &[u8],
        width: u32,
        height: u32,
        appearance: impl Into<FolderPreviewVariant>,
    ) -> bool {
        let source = FolderPreviewSource::capture(path, None);
        self.put_folder_preview_inner(
            path,
            bucket,
            FolderPreviewPixels {
                rgba,
                width,
                height,
            },
            appearance.into(),
            source.as_ref(),
            None,
        )
    }

    /// Returns source freshness after all writer-lock waits have completed.
    /// Filesystem metadata is checked only after the writer lock is released.
    pub fn put_folder_preview_checked(
        &self,
        path: &Path,
        bucket: u32,
        pixels: FolderPreviewPixels<'_>,
        appearance: impl Into<FolderPreviewVariant>,
        source: &FolderPreviewSource,
        validity: &FolderPreviewValidity,
    ) -> bool {
        let fresh_before_commit = self.put_folder_preview_inner(
            path,
            bucket,
            pixels,
            appearance.into(),
            Some(source),
            Some(validity),
        );
        fresh_before_commit && source.is_current()
    }

    fn put_folder_preview_inner(
        &self,
        path: &Path,
        bucket: u32,
        pixels: FolderPreviewPixels<'_>,
        appearance: FolderPreviewVariant,
        source: Option<&FolderPreviewSource>,
        validity: Option<&FolderPreviewValidity>,
    ) -> bool {
        let FolderPreviewPixels {
            rgba,
            width,
            height,
        } = pixels;
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4));
        if expected != Some(rgba.len()) || width == 0 || height == 0 {
            return true;
        }
        let version = appearance.cache_version(FOLDER_PREVIEW_CACHE_FORMAT_VERSION);
        let fingerprint = source.map(FolderPreviewSource::fingerprint);
        let cover = source.and_then(FolderPreviewSource::cover);
        let expected_hash = source.and_then(|s| s.cover_hash);
        let source_fresh = source.is_none_or(FolderPreviewSource::is_current);
        if !source_fresh {
            return false;
        }
        if validity.is_some_and(|token| !token.is_current()) {
            return true;
        }

        if cover.is_none() {
            let db = self.write_lock();
            if validity.is_some_and(|token| !token.is_current())
                || preserves_larger_variant(&db, path, version, bucket, fingerprint, None)
            {
                return true;
            }
        }

        let data = pixels.encode();
        // Invalidation can occur while encoding; never resurrect its old cache entry.
        if source.is_some_and(|source| !source.is_current()) {
            return false;
        }
        if validity.is_some_and(|token| !token.is_current()) {
            return true;
        }
        // Metadata I/O and compression must not hold the shared SQLite writer lock.
        let mut db = self.write_lock();
        if validity.is_some_and(|token| !token.is_current()) {
            return true;
        }
        // Even if persistence fails, the composed image can be displayed.
        // Register it before releasing the writer so its next thumbnail
        // commit still reaches the UI.
        let remember_unstored_cover = || {
            if let Some(cover) = cover {
                self.cover_changes.lock().wait_for_cover(path, cover);
            }
        };
        let Some(data) = data else {
            remember_unstored_cover();
            return true;
        };
        // The preview and its cover record are stored together or not at all;
        // IMMEDIATE reports a file held by another window before either.
        let Ok(tx) = self.begin_update(&mut db) else {
            remember_unstored_cover();
            return true;
        };
        if validity.is_some_and(|token| !token.is_current()) {
            return true;
        }
        // Check the bytes actually used by the composer. A regeneration can
        // finish during WebP encoding without touching either source mtime.
        let cover_hash = if let Some(cover) = cover {
            let Ok(current) = Self::stored_thumbnail_hash(&tx, cover) else {
                return false;
            };
            if expected_hash.is_some() && current != expected_hash {
                return false;
            }
            current
        } else {
            None
        };
        if preserves_larger_variant(&tx, path, version, bucket, fingerprint, cover_hash.as_ref()) {
            if let Some(cover) = cover {
                self.cover_changes
                    .lock()
                    .track_cover(path, cover, cover_hash);
            }
            return true;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let stored = tx
            .execute(
                "INSERT OR REPLACE INTO folder_preview_variants
                 (folder_path, data, width, height, bucket_size, format_version, created_at, source_fingerprint, cover_hash)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                params![path.to_string_lossy(), &data[..], width, height, bucket, version, now, fingerprint, cover_hash],
            )
            // Stored the same way as `thumbnails.path`, so clears can match them.
            .and_then(|_| match cover {
                Some(cover) => tx.execute(
                    "INSERT OR REPLACE INTO folder_preview_covers (folder_path, cover_path, cover_hash) VALUES (?, ?, ?)",
                    params![path.to_string_lossy(), cover.to_string_lossy(), cover_hash],
                ),
                None => tx.execute(
                    "DELETE FROM folder_preview_covers WHERE folder_path = ?",
                    params![path.to_string_lossy()],
                ),
            })
            .and_then(|_| tx.commit());
        if let Err(error) = stored {
            remember_unstored_cover();
            log::debug!("[FOLDER PREVIEW CACHE] Preview not stored: {error}");
        } else if let Some(cover) = cover {
            self.cover_changes
                .lock()
                .track_cover(path, cover, cover_hash);
        }
        true
    }
}
