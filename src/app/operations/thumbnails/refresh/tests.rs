use super::*;
use crate::workers::thumbnail::worker::decode_cache_entry;
use image::{Rgba, RgbaImage};

fn frame() -> RgbaImage {
    RgbaImage::from_pixel(32, 18, Rgba([235, 15, 25, 255]))
}

#[test]
fn paused_frame_wins_over_automatic_jobs_and_serves_every_bucket() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mkv");
    std::fs::write(&path, b"video").unwrap();
    let file = FileEntry::from_path(path.clone(), false);
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let earlier = cache.begin_thumbnail_extraction(&path);
    let manual = cache.begin_manual_thumbnail(&path);
    let concurrent = cache.begin_thumbnail_extraction(&path);
    let late = cache.begin_thumbnail_extraction(&path);
    let modified = path.metadata().unwrap().modified().unwrap();
    let automatic = |job| {
        cache
            .put_versioned(&path, modified, 512, &[255; 16], [2, 2], Some(job))
            .unwrap()
    };
    assert!(automatic(&concurrent).is_some());
    let data = store_frame(&cache, &manual, file, frame(), 7, 3).unwrap();
    assert_eq!((data.generation, data.request_epoch), (7, 3));
    assert_eq!(data.requested_bucket, DETAIL_PREVIEW_SIZE);
    assert_eq!(data.image_data.as_slice(), frame().as_raw());
    assert!(automatic(&earlier).is_none());
    assert!(automatic(&late).is_none());
    assert!(cache.begin_thumbnail_extraction(&path).is_current());
    for size in [64, 256, 512] {
        let entry = cache.get(&path, modified).unwrap();
        let (rgba, _, _) = decode_cache_entry(entry, size).unwrap();
        assert!(rgba[0] > 200 && rgba[1] < 40 && rgba[2] < 50);
    }
    assert_eq!(std::fs::read(path).unwrap(), b"video");
}

#[test]
fn stale_or_cancelled_frame_preserves_the_cached_thumbnail() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mp4");
    std::fs::write(&path, b"video").unwrap();
    let file = FileEntry::from_path(path.clone(), false);
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let cancelled = cache.begin_manual_thumbnail(&path);
    let modified = path.metadata().unwrap().modified().unwrap();
    cache.put(&path, modified, 512, &[255; 16], 2, 2).unwrap();
    let previous = cache.get_latest(&path).unwrap().data;
    assert!(store_frame(&cache, &cancelled, file.clone(), frame(), 0, 0).is_none());
    let manual = cache.begin_manual_thumbnail(&path);
    let mut stale = file;
    stale.size += 1;
    assert!(store_frame(&cache, &manual, stale, frame(), 0, 0).is_none());
    assert_eq!(cache.get_latest(&path).unwrap().data, previous);
}
