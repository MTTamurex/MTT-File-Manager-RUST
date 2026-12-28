use super::*;
use crate::domain::folder_appearance::FolderAppearance;
use crate::domain::folder_preview_validity::FolderPreviewValidity;
use crate::infrastructure::disk_cache::{FolderPreviewPixels, FolderPreviewSource};

mod invalidation;
mod rename;

fn write_thumbnail(cache: &ThumbnailDiskCache, cover: &Path, red: u8) -> [u8; 32] {
    let modified = cover.metadata().unwrap().modified().unwrap();
    cache
        .put_versioned(
            cover,
            modified,
            512,
            &[red, 32, 64, 255].repeat(16 * 16),
            [16, 16],
            None,
        )
        .unwrap()
        .unwrap()
}

fn write_preview(
    cache: &ThumbnailDiskCache,
    folder: &Path,
    source: &FolderPreviewSource,
    appearance: FolderAppearance,
    size: u32,
) -> bool {
    cache.put_folder_preview_checked(
        folder,
        size,
        FolderPreviewPixels {
            rgba: &[90, 140, 10, 255].repeat((size * size) as usize),
            width: size,
            height: size,
        },
        appearance,
        source,
        &FolderPreviewValidity::default(),
    )
}

#[test]
fn folder_preview_manual_refresh_tracks_only_changed_cover_across_all_colors() {
    let dir = tempfile::tempdir().unwrap();
    let cache_dir = dir.path().join("cache");
    let cache = ThumbnailDiskCache::new(cache_dir.clone()).unwrap();
    let folder = dir.path().join("folder");
    let other = dir.path().join("other");
    std::fs::create_dir(&folder).unwrap();
    std::fs::create_dir(&other).unwrap();
    let cover = folder.join("clip.mp4");
    let unrelated = other.join("cover.jpg");
    std::fs::write(&cover, b"video").unwrap();
    std::fs::write(&unrelated, b"image").unwrap();
    let mut old = FolderPreviewSource::capture(&folder, Some(&cover)).unwrap();
    old.cover_hash = Some(write_thumbnail(&cache, &cover, 12));
    let mut unchanged = FolderPreviewSource::capture(&other, Some(&unrelated)).unwrap();
    unchanged.cover_hash = Some(write_thumbnail(&cache, &unrelated, 12));
    for color in FolderAppearance::ALL {
        assert!(write_preview(&cache, &folder, &old, color, 32));
        assert!(write_preview(&cache, &other, &unchanged, color, 32));
    }
    // The preview panel removes the file thumbnail before regenerating it.
    cache.remove_cache_for_path(&cover);
    assert_eq!(Some(write_thumbnail(&cache, &cover, 12)), old.cover_hash);
    assert!(cache.get_latest(&cover).is_some());
    assert!(cache.take_changed_covers().is_empty());
    assert!(cache.get_folder_preview_cache(&folder, 32).is_some());

    cache.remove_cache_for_path(&cover);
    let mut new = old.clone();
    new.cover_hash = Some(write_thumbnail(&cache, &cover, 230));
    assert!(
        old.is_current(),
        "file and directory metadata did not change"
    );
    assert_ne!(old.cover_hash, new.cover_hash);
    assert_eq!(cache.folder_cover_version(&folder, &cover), new.cover_hash);
    assert_eq!(
        cache.take_changed_covers(),
        HashSet::from([(folder.clone(), cover.clone())])
    );
    assert!(!cache.has_changed_covers());
    for color in FolderAppearance::ALL {
        assert!(cache
            .get_folder_preview_snapshot(&folder, 16, color.into(), Some(&cover))
            .is_none());
        assert!(cache
            .get_folder_preview_snapshot(&other, 32, color.into(), Some(&unrelated))
            .is_some());
    }
    // An older larger preview must neither block nor overwrite a replacement.
    assert!(write_preview(
        &cache,
        &folder,
        &new,
        FolderAppearance::Original,
        16
    ));
    assert!(!write_preview(
        &cache,
        &folder,
        &old,
        FolderAppearance::Original,
        32
    ));
    assert!(cache
        .get_folder_preview_for_source(&folder, 16, FolderAppearance::Original, &old)
        .is_none());
    drop(cache);
    let cache = ThumbnailDiskCache::new(cache_dir).unwrap();
    for color in FolderAppearance::ALL {
        let snapshot = cache.get_folder_preview_snapshot(&folder, 16, color.into(), Some(&cover));
        if color == FolderAppearance::Original {
            assert_eq!(snapshot.unwrap().cover_hash, new.cover_hash);
        } else {
            assert!(snapshot.is_none());
        }
        assert!(cache
            .get_folder_preview_snapshot(&other, 32, color.into(), Some(&unrelated))
            .is_some());
    }
}

#[test]
fn folder_preview_first_composition_rejects_a_concurrent_thumbnail_change() {
    let dir = tempfile::tempdir().unwrap();
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let folder = dir.path();
    let cover = folder.join("image.jpg");
    std::fs::write(&cover, b"image").unwrap();
    let mut source = FolderPreviewSource::capture(folder, Some(&cover)).unwrap();
    source.cover_hash = Some(write_thumbnail(&cache, &cover, 10));
    let replacement = write_thumbnail(&cache, &cover, 220);
    assert!(!write_preview(
        &cache,
        folder,
        &source,
        FolderAppearance::Original,
        16
    ));
    assert!(cache.get_folder_preview_cache(folder, 16).is_none());
    assert!(!cache.has_changed_covers());
    source.cover_hash = Some(replacement);
    assert!(write_preview(
        &cache,
        folder,
        &source,
        FolderAppearance::Original,
        16
    ));
    assert_eq!(
        cache.folder_cover_version(folder, &cover),
        Some(replacement)
    );
}

#[test]
fn folder_preview_late_thumbnail_writes_cannot_undo_a_refresh() {
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let cover = Path::new("cover.jpg");
    let modified = std::time::UNIX_EPOCH;
    let old = cache.begin_thumbnail_extraction(cover);
    let old_cover = cache.begin_cover_extraction(cover, Default::default());
    let unrelated = cache.begin_thumbnail_extraction(Path::new("other.jpg"));
    cache.remove_cache_for_path(cover);
    let persist = |job: &ThumbnailExtraction, red: u8| {
        cache
            .put_versioned(
                cover,
                modified,
                512,
                &[red, 0, 0, 255].repeat(4),
                [2, 2],
                Some(job),
            )
            .unwrap()
    };
    assert!(persist(&old, 10).is_none());
    assert!(persist(&old_cover, 10).is_none());
    assert!(cache.get_latest(cover).is_none());
    let file = cache.begin_thumbnail_extraction(cover);
    let folder = cache.begin_cover_extraction(cover, Default::default());
    let expected = persist(&file, 210).unwrap();
    assert!(persist(&folder, 50).is_none());
    assert!(unrelated.is_current());
    assert_eq!(
        *blake3::hash(&cache.get_latest(cover).unwrap().data).as_bytes(),
        expected
    );

    // Reverse the write order. The asynchronous writer must still publish
    // the file pixels that were already delivered to the grid.
    cache.remove_cache_for_path(cover);
    let file = cache.begin_thumbnail_extraction(cover);
    let folder = cache.begin_cover_extraction(cover, Default::default());
    let speculative = persist(&folder, 50).unwrap();
    assert_ne!(speculative, expected);
    assert!(persist(&folder, 70).is_none());
    assert_eq!(persist(&file, 210), Some(expected));
    assert_eq!(
        *blake3::hash(&cache.get_latest(cover).unwrap().data).as_bytes(),
        expected
    );
}

#[test]
fn folder_preview_placeholder_cannot_miss_a_concurrent_thumbnail_commit() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let cover = folder.join("cover.png");
    std::fs::write(&cover, b"image").unwrap();
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let pending = cache.begin_cover_extraction(&cover, Default::default());
    write_thumbnail(&cache, &cover, 20);
    assert!(!cache.wait_for_cover_thumbnail(folder, &cover, &pending));
    assert!(!cache.is_folder_cover(&cover));

    let pending = cache.begin_cover_extraction(&cover, Default::default());
    assert!(cache.wait_for_cover_thumbnail(folder, &cover, &pending));
    write_thumbnail(&cache, &cover, 45);
    assert_eq!(
        cache.take_changed_covers(),
        HashSet::from([(folder.to_owned(), cover.clone())])
    );
    assert!(!cache.is_folder_cover(&cover));
    write_thumbnail(&cache, &cover, 45);
    assert!(!cache.has_changed_covers());

    // Recover via a cached thumbnail after a failed preview write. Once a
    // dependency exists, an identical thumbnail must not wake the folder.
    let retry = cache.begin_cover_extraction(&cover, Default::default());
    assert!(cache.wait_for_cover_thumbnail(folder, &cover, &retry));
    let source = FolderPreviewSource::capture(folder, Some(&cover)).unwrap();
    assert!(write_preview(
        &cache,
        folder,
        &source,
        FolderAppearance::Original,
        16
    ));
    write_thumbnail(&cache, &cover, 45);
    assert!(!cache.has_changed_covers());
}

#[test]
fn folder_preview_late_placeholder_cannot_mask_the_new_cover_change() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let old = folder.join("first.jpg");
    let current = folder.join("second.jpg");
    std::fs::write(&old, b"image").unwrap();
    std::fs::write(&current, b"image").unwrap();
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let pending = cache.begin_cover_extraction(&old, Default::default());
    assert!(cache.wait_for_cover_thumbnail(folder, &old, &pending));
    let mut source = FolderPreviewSource::capture(folder, Some(&current)).unwrap();
    source.cover_hash = Some(write_thumbnail(&cache, &current, 20));
    assert!(write_preview(
        &cache,
        folder,
        &source,
        FolderAppearance::Original,
        16
    ));
    write_thumbnail(&cache, &current, 100);
    write_thumbnail(&cache, &current, 180);
    write_thumbnail(&cache, &old, 40);
    let changes = cache.take_changed_covers();
    assert!(changes.contains(&(folder.to_owned(), current)));
    assert_eq!(changes.len(), 2);
}

#[test]
fn folder_preview_migration_keeps_old_artwork_until_its_thumbnail_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("folder");
    let cover = folder.join("image.png");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(&cover, b"image").unwrap();
    let old = webp::Encoder::from_rgba(&[255; 16 * 16 * 4], 16, 16).encode_lossless();
    let version =
        FolderAppearance::Original.cache_version(super::super::FOLDER_PREVIEW_CACHE_FORMAT_VERSION);
    {
        let db = Connection::open(dir.path().join("thumbnails.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE folder_preview_variants (
                folder_path TEXT, data BLOB, width INTEGER, height INTEGER,
                bucket_size INTEGER, format_version INTEGER, created_at INTEGER,
                source_fingerprint TEXT, PRIMARY KEY (folder_path, format_version));
             CREATE TABLE folder_preview_covers (folder_path TEXT PRIMARY KEY, cover_path TEXT);",
        )
        .unwrap();
        db.execute(
            "INSERT INTO folder_preview_variants VALUES (?1, ?2, 16, 16, 16, ?3, 1, NULL)",
            params![folder.to_string_lossy(), &old[..], version],
        )
        .unwrap();
        db.execute(
            "INSERT INTO folder_preview_covers VALUES (?1, ?2)",
            params![folder.to_string_lossy(), cover.to_string_lossy()],
        )
        .unwrap();
    }
    let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).unwrap();
    assert!(cache.get_folder_preview_cache(&folder, 16).is_some());
    let hash = write_thumbnail(&cache, &cover, 10);
    assert_eq!(
        cache.take_changed_covers(),
        HashSet::from([(folder.clone(), cover.clone())])
    );
    assert_eq!(cache.folder_cover_version(&folder, &cover), Some(hash));
    assert!(cache.get_folder_preview_cache(&folder, 16).is_none());
}

#[test]
fn folder_preview_failed_first_preview_write_still_tracks_the_displayed_cover() {
    let dir = tempfile::tempdir().unwrap();
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let folder = dir.path();
    let cover = folder.join("image.jpg");
    std::fs::write(&cover, b"image").unwrap();
    let mut source = FolderPreviewSource::capture(folder, Some(&cover)).unwrap();
    source.cover_hash = Some(write_thumbnail(&cache, &cover, 10));
    cache
        .writer
        .lock()
        .execute_batch(
            "CREATE TRIGGER reject_cover BEFORE INSERT ON folder_preview_covers
             BEGIN SELECT RAISE(ABORT, 'simulated failure'); END;",
        )
        .unwrap();
    assert!(write_preview(
        &cache,
        folder,
        &source,
        FolderAppearance::Original,
        16
    ));
    assert!(cache.get_folder_preview_cache(folder, 16).is_none());
    assert!(cache.is_folder_cover(&cover));
    assert!(!cache.has_changed_covers());
    write_thumbnail(&cache, &cover, 210);
    assert_eq!(
        cache.take_changed_covers(),
        HashSet::from([(folder.to_owned(), cover.clone())])
    );
    assert!(!cache.is_folder_cover(&cover));
}

#[test]
fn folder_preview_failed_thumbnail_update_keeps_previous_image_and_sends_no_change() {
    let dir = tempfile::tempdir().unwrap();
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let folder = dir.path();
    let cover = folder.join("image.jpg");
    std::fs::write(&cover, b"image").unwrap();
    let mut source = FolderPreviewSource::capture(folder, Some(&cover)).unwrap();
    source.cover_hash = Some(write_thumbnail(&cache, &cover, 10));
    assert!(write_preview(
        &cache,
        folder,
        &source,
        FolderAppearance::Original,
        16
    ));
    let before = cache.get_latest(&cover).unwrap().data;
    cache
        .writer
        .lock()
        .execute_batch(
            "CREATE TRIGGER reject_update BEFORE UPDATE ON folder_preview_covers
         BEGIN SELECT RAISE(ABORT, 'simulated failure'); END;",
        )
        .unwrap();
    let modified = cover.metadata().unwrap().modified().unwrap();
    assert!(cache.put(&cover, modified, 512, &[255; 16], 2, 2).is_err());
    assert_eq!(cache.get_latest(&cover).unwrap().data, before);
    assert!(cache.get_folder_preview_cache(folder, 16).is_some());
    assert!(!cache.has_changed_covers());
}
