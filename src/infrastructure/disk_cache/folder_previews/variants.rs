/// Add variant storage without rewriting or discarding the existing preview cache.
pub(crate) fn initialize_variant_table(conn: &rusqlite::Connection) {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS folder_preview_variants (
            folder_path TEXT NOT NULL,
            data BLOB NOT NULL,
            width INTEGER NOT NULL,
            height INTEGER NOT NULL,
            bucket_size INTEGER NOT NULL DEFAULT 256,
            format_version INTEGER NOT NULL,
            created_at INTEGER NOT NULL,
            PRIMARY KEY (folder_path, format_version)
        )",
        [],
    )
    .unwrap_or_else(|error| {
        log::warn!("[FOLDER PREVIEW CACHE] Failed to create variant table: {error}");
        0
    });
    // INSERT OR REPLACE keeps only the latest custom RGB for each folder.
    // Preset versions are non-negative and keep their independent entries.
    if let Err(error) = conn.execute(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_folder_preview_custom
         ON folder_preview_variants(folder_path) WHERE format_version < 0",
        [],
    ) {
        log::warn!("[FOLDER PREVIEW CACHE] Failed to index custom colours: {error}");
    }
    // Keep a separate, bounded custom-color slot for the open style.
    let open_custom = crate::domain::folder_appearance::FolderPreviewVariant::OPEN_CUSTOM_BASE;
    if let Err(error) = conn.execute(
        &format!(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_folder_preview_open_custom
                  ON folder_preview_variants(folder_path) WHERE format_version >= {open_custom}"
        ),
        [],
    ) {
        log::warn!("[FOLDER PREVIEW CACHE] Failed to index open custom colours: {error}");
    }
    // Existing rows remain intact but must be recomposed once before source-validated reuse.
    let _ = conn.execute(
        "ALTER TABLE folder_preview_variants ADD COLUMN source_fingerprint TEXT",
        [],
    );
    // The image each stored preview was built from: clears keep or delete
    // these file thumbnails depending on whether folder previews use them.
    conn.execute(
        "CREATE TABLE IF NOT EXISTS folder_preview_covers (
            folder_path TEXT PRIMARY KEY,
            cover_path TEXT NOT NULL
        )",
        [],
    )
    .unwrap_or_else(|error| {
        log::warn!("[FOLDER PREVIEW CACHE] Failed to create cover table: {error}");
        0
    });
    // Each color remembers the thumbnail it used. The cover row tracks the
    // latest thumbnail, even across a manual removal followed by regeneration.
    // Existing NULL/NULL pairs remain readable without rebuilding the cache.
    let _ = conn.execute(
        "ALTER TABLE folder_preview_variants ADD COLUMN cover_hash BLOB",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE folder_preview_covers ADD COLUMN cover_hash BLOB",
        [],
    );
    if let Err(error) = conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_preview_cover_path ON folder_preview_covers(cover_path)",
        [],
    ) {
        log::warn!("[FOLDER PREVIEW CACHE] Failed to index cover paths: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::domain::folder_appearance::FolderAppearance;

    fn put_variants(cache: &ThumbnailDiskCache, folder: &Path) {
        for appearance in FolderAppearance::ALL {
            let pixels = [20, 80, 120, 255].repeat(16 * 16);
            cache.put_folder_preview_for_appearance(folder, 16, &pixels, 16, 16, appearance);
        }
    }

    fn assert_absent(cache: &ThumbnailDiskCache, folder: &Path) {
        for appearance in FolderAppearance::ALL {
            assert!(cache
                .get_folder_preview_for_appearance(folder, 16, appearance)
                .is_none());
        }
    }

    #[test]
    fn classic_and_open_covers_have_separate_slots_including_custom_colors() {
        use crate::domain::folder_appearance::FolderPreviewStyle;
        let cache = ThumbnailDiskCache::new_in_memory().unwrap();
        let folder = Path::new("folder");
        let open = |color| FolderPreviewVariant {
            color,
            style: FolderPreviewStyle::Open,
        };
        let classic_pixels = [30, 10, 90, 255].repeat(16 * 16);
        let open_pixels = [240, 50, 10, 255].repeat(16 * 16);
        for color in FolderAppearance::ALL {
            cache.put_folder_preview_for_appearance(folder, 16, &classic_pixels, 16, 16, color);
            assert!(cache
                .get_folder_preview_for_appearance(folder, 16, open(color))
                .is_none());
            cache.put_folder_preview_for_appearance(folder, 16, &open_pixels, 16, 16, open(color));
            let classic = cache
                .get_folder_preview_for_appearance(folder, 16, color)
                .unwrap();
            let opened = cache
                .get_folder_preview_for_appearance(folder, 16, open(color))
                .unwrap();
            assert!(classic.0[0] < 80 && opened.0[0] > 200);
            if matches!(color, FolderAppearance::Custom(_)) {
                let next = open(FolderAppearance::Custom([1, 2, 3]));
                cache.put_folder_preview_for_appearance(folder, 16, &open_pixels, 16, 16, next);
                assert!(cache
                    .get_folder_preview_for_appearance(folder, 16, open(color))
                    .is_none());
                assert!(cache
                    .get_folder_preview_for_appearance(folder, 16, color)
                    .is_some());
                assert!(cache
                    .get_folder_preview_for_appearance(folder, 16, next)
                    .is_some());
            }
        }
    }

    #[test]
    fn folder_appearance_changes_preserve_independent_variants_at_different_resolutions() {
        use FolderAppearance::{BlueGray, DarkSlateBlue, Lavender, Original, PastelYellow};
        let dir = tempfile::tempdir().unwrap();
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).unwrap();
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        let variants = [
            (Original, 128, [240, 180, 50, 255]),
            (PastelYellow, 64, [232, 216, 138, 255]),
            (BlueGray, 32, [143, 175, 196, 255]),
            (DarkSlateBlue, 16, [70, 93, 112, 255]),
            (Lavender, 8, [181, 166, 203, 255]),
            (Original, 4, [240, 180, 50, 255]),
        ];
        for (appearance, size, color) in variants {
            let pixels = color.repeat(size as usize * size as usize);
            cache.put_folder_preview_for_appearance(&folder, size, &pixels, size, size, appearance);
        }
        for (appearance, size, color) in variants {
            let expected = color.repeat(size as usize * size as usize);
            let (decoded, _, _, _) = cache
                .get_folder_preview_for_appearance(&folder, size, appearance)
                .expect("switching colors must reuse the matching variant");
            assert_eq!(decoded.len(), expected.len());
            // Stored lossy (q90): solid colors round-trip within a small RGB
            // delta; alpha is lossless and stays exact.
            for (decoded_px, expected_px) in decoded
                .as_chunks::<4>()
                .0
                .iter()
                .zip(expected.as_chunks::<4>().0)
            {
                assert_eq!(decoded_px[3], expected_px[3], "alpha must stay exact");
                for channel in 0..3 {
                    let delta = i32::from(decoded_px[channel]) - i32::from(expected_px[channel]);
                    assert!(
                        delta.abs() <= 8,
                        "solid color channel {channel} drifted by {delta}"
                    );
                }
            }
        }
    }

    #[test]
    fn folder_preview_variants_survive_reopening_cache() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        {
            let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).unwrap();
            put_variants(&cache, &folder);
        }
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).unwrap();
        for appearance in FolderAppearance::ALL {
            assert!(cache
                .get_folder_preview_for_appearance(&folder, 16, appearance)
                .is_some());
        }
    }

    #[test]
    fn changing_custom_colour_reuses_one_slot_and_keeps_presets() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).unwrap();
        let first = FolderAppearance::Custom([10, 20, 30]);
        let second = FolderAppearance::Custom([10, 20, 31]);
        let preset = FolderAppearance::BlueGray;
        let cached = |appearance| {
            cache
                .get_folder_preview_for_appearance(&folder, 16, appearance)
                .is_some()
        };
        for appearance in [preset, first, second] {
            assert!(!cached(appearance));
            let [r, g, b] = appearance.color().unwrap();
            let pixels = [r, g, b, 255].repeat(16 * 16);
            cache.put_folder_preview_for_appearance(&folder, 16, &pixels, 16, 16, appearance);
            assert!(cached(appearance));
        }
        assert!(!cached(first));
        assert!(cached(preset));
    }

    #[test]
    fn folder_preview_invalidation_removes_all_variants() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).unwrap();
        put_variants(&cache, &folder);
        cache.remove_folder_preview_cache(&folder);
        assert_absent(&cache, &folder);
        put_variants(&cache, &folder);
        cache.remove_cache_for_path(&folder);
        assert_absent(&cache, &folder);
    }

    #[test]
    fn folder_preview_gc_collects_variants_without_legacy_rows() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).unwrap();
        let folder = dir.path().join("missing-folder");
        put_variants(&cache, &folder);
        assert_eq!(cache.garbage_collect(), FolderAppearance::ALL.len());
        assert_absent(&cache, &folder);
        put_variants(&cache, &folder);
        // A single folder means rowid sampling always includes at least one variant.
        assert_eq!(
            cache.garbage_collect_incremental(100),
            FolderAppearance::ALL.len()
        );
        assert_absent(&cache, &folder);
    }

    #[test]
    fn folder_previews_reject_overflow_artwork_without_deleting_old_rows() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).unwrap();
        let folder = dir.path().join("folder");
        let pixels = [230, 210, 140, 255].repeat(16 * 16);
        let data = webp::Encoder::from_rgba(&pixels, 16, 16)
            .encode_lossless()
            .to_vec();
        for table in ["folder_previews", "folder_preview_variants"] {
            for appearance in FolderAppearance::ALL {
                cache
                    .writer
                    .lock()
                    .execute(
                        &format!(
                            "INSERT OR REPLACE INTO {table}
                        (folder_path, data, width, height, bucket_size, format_version, created_at)
                        VALUES (?, ?, 16, 16, 16, ?, 1)"
                        ),
                        params![folder.to_string_lossy(), data, appearance.cache_version(2)],
                    )
                    .unwrap();
                assert!(cache
                    .get_folder_preview_for_appearance(&folder, 16, appearance)
                    .is_none());
                let count: i64 = cache
                    .reader
                    .lock()
                    .query_row(
                        &format!("SELECT COUNT(*) FROM {table} WHERE format_version = ?"),
                        [appearance.cache_version(2)],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(count, 1, "old artwork must remain stored but not reused");
            }
        }
        put_variants(&cache, &folder);
        for appearance in FolderAppearance::ALL {
            assert!(cache
                .get_folder_preview_for_appearance(&folder, 16, appearance)
                .is_some());
        }
    }

    #[test]
    fn folder_preview_reads_legacy_cached_artwork_without_recomposition() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).unwrap();
        let folder = dir.path().join("folder");
        let pixels = [230, 210, 140, 255].repeat(16 * 16);
        let data = webp::Encoder::from_rgba(&pixels, 16, 16)
            .encode_lossless()
            .to_vec();
        let appearance = FolderAppearance::PastelYellow;
        cache.writer.lock().execute(
            "INSERT INTO folder_previews (folder_path, data, width, height, bucket_size, format_version, created_at)
             VALUES (?, ?, 16, 16, 16, ?, 1)",
            params![folder.to_string_lossy(), data, appearance.cache_version(FOLDER_PREVIEW_CACHE_FORMAT_VERSION)],
        ).unwrap();
        let (decoded, _, _, _) = cache
            .get_folder_preview_for_appearance(&folder, 16, appearance)
            .unwrap();
        assert_eq!(decoded, pixels);
        put_variants(&cache, &folder);
        let count: i64 = cache
            .reader
            .lock()
            .query_row("SELECT COUNT(*) FROM folder_previews", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1, "legacy cache must remain intact");
    }
}
