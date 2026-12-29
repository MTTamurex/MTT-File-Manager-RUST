use crate::infrastructure::disk_cache::{ThumbnailCacheEntry, ThumbnailDiskCache, ThumbnailSource};
use crate::workers::thumbnail::processing::resize::SizedRgba;
use std::path::Path;

pub(super) fn try_cached_content_thumbnail(
    disk_cache: &ThumbnailDiskCache,
    media_path: &Path,
    source: ThumbnailSource,
    bucket_size: u32,
) -> Option<(SizedRgba, [u8; 32])> {
    let entry = disk_cache.get_thumbnail_for_source(media_path, source)?;
    let hash = *blake3::hash(&entry.data).as_bytes();
    Some((
        decode_content_thumbnail_cache_entry(entry, bucket_size)?,
        hash,
    ))
}

fn decode_content_thumbnail_cache_entry(
    entry: ThumbnailCacheEntry,
    bucket_size: u32,
) -> Option<(Vec<u8>, u32, u32)> {
    if !entry.satisfies_request(bucket_size) {
        return None;
    }

    // Check the actual WebP dimensions against the bounded cache entry before
    // decoding. Keep all the pixels for the composer's single resize.
    let info = webp::BitstreamFeatures::new(&entry.data)?;
    if (info.width(), info.height()) != (entry.width, entry.height) {
        return None;
    }
    let image = webp::Decoder::new(&entry.data).decode()?;
    let rgba = image.to_image().into_rgba8();
    Some((rgba.into_raw(), entry.width, entry.height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use std::time::UNIX_EPOCH;
    use tempfile::tempdir;

    fn rgba(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..(width * height) {
            out.extend_from_slice(&color);
        }
        out
    }

    #[test]
    fn cached_content_thumbnail_keeps_full_resolution_until_composition() {
        let dir = tempdir().expect("create temp dir");
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).expect("create cache");
        let media_path = dir.path().join("cover.jpg");
        let modified = UNIX_EPOCH + Duration::from_secs(42);

        cache
            .put(
                &media_path,
                modified,
                512,
                &rgba(512, 512, [255, 0, 0, 255]),
                512,
                512,
            )
            .expect("cache thumbnail");

        let ((data, width, height), _) =
            try_cached_content_thumbnail(&cache, &media_path, modified.into(), 128)
                .expect("larger cached thumbnail should satisfy folder preview content");

        assert_eq!((width, height), (512, 512));
        assert_eq!(data.len(), 512 * 512 * 4);
    }

    #[test]
    fn folder_cover_thumbnail_checks_webp_size_and_preserves_alpha() {
        let pixels = [10, 20, 30, 130].repeat(32 * 16);
        let mut entry = ThumbnailCacheEntry {
            data: webp::Encoder::from_rgba(&pixels, 32, 16)
                .encode_lossless()
                .to_vec(),
            width: 32,
            height: 16,
            requested_size: 512,
            modified_at: 0,
        };
        let decoded = decode_content_thumbnail_cache_entry(entry.clone(), 128).unwrap();
        assert_eq!(decoded, (pixels, 32, 16));
        entry.height = 32;
        assert!(decode_content_thumbnail_cache_entry(entry, 128).is_none());
    }

    #[test]
    fn folder_cover_thumbnail_rejects_same_second_edits() {
        let dir = tempdir().unwrap();
        let cache = ThumbnailDiskCache::new(dir.path().to_path_buf()).unwrap();
        let path = dir.path().join("cover.jpg");
        let old = UNIX_EPOCH + Duration::from_millis(100_100);
        let changed = UNIX_EPOCH + Duration::from_millis(100_200);
        cache
            .put(&path, old, 32, &rgba(32, 32, [100, 120, 140, 255]), 32, 32)
            .unwrap();
        assert!(try_cached_content_thumbnail(&cache, &path, old.into(), 32).is_some());
        assert!(try_cached_content_thumbnail(&cache, &path, changed.into(), 32).is_none());
    }
}
