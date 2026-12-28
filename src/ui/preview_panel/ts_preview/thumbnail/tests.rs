use super::*;
use crate::ui::preview_panel::ts_preview::{
    allows_thumbnail, classify, invalidate, retain_selection, set_status,
};

fn fixture() -> (egui::Context, FileEntry, Arc<ThumbnailDiskCache>) {
    let ctx = egui::Context::default();
    let cache = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
    let mut file = FileEntry::from_path("clip.ts".into(), false);
    file.modified = 42;
    cache
        .put(
            &file.path,
            UNIX_EPOCH + Duration::from_secs(file.modified),
            DETAIL_PREVIEW_SIZE,
            &[255; 16],
            2,
            2,
        )
        .unwrap();
    (ctx, file, cache)
}

fn wait_for_cache(ctx: &egui::Context) {
    let lookup = ctx.data(|data| {
        data.get_temp::<State>(state_id())
            .unwrap()
            .thumbnail
            .unwrap()
    });
    lookup.result.wait();
}

#[test]
fn saved_thumbnail_is_ready_while_the_signature_is_still_pending() {
    let (ctx, file, cache) = fixture();
    assert_eq!(classify(&ctx, &file), Some(Status::Loading));
    assert!(allows_thumbnail(&file, classify(&ctx, &file)));
    assert!(poll_cached_thumbnail(&ctx, &file, &cache, 7, 4).is_pending());
    wait_for_cache(&ctx);
    let Poll::Ready(Some(image)) = poll_cached_thumbnail(&ctx, &file, &cache, 7, 4) else {
        panic!("expected cached pixels without a classification or a source file");
    };
    assert_eq!(classify(&ctx, &file), Some(Status::Loading));
    assert_eq!(image.path, file.path);
    assert_eq!((image.width, image.height), (2, 2));
    assert_eq!((image.generation, image.request_epoch), (7, 4));
    assert!(image.premultiplied);
    assert_eq!(image.image_data.len(), 16);

    set_status(&ctx, &file, Status::Unavailable);
    assert!(allows_thumbnail(&file, classify(&ctx, &file)));
    set_status(&ctx, &file, Status::Text);
    assert!(!allows_thumbnail(&file, classify(&ctx, &file)));
    assert!(matches!(
        poll_cached_thumbnail(&ctx, &file, &cache, 7, 4),
        Poll::Ready(None)
    ));
}

#[test]
fn watched_ts_does_not_paint_saved_pixels_from_before_a_rewrite() {
    let (ctx, file, cache) = fixture();
    classify(&ctx, &file);
    assert!(poll_cached_thumbnail(&ctx, &file, &cache, 1, 0).is_pending());
    wait_for_cache(&ctx);
    cache.invalidate_ts_thumbnail(&file.path);
    invalidate(&ctx, &file.path);
    classify(&ctx, &file);
    assert!(matches!(
        poll_cached_thumbnail(&ctx, &file, &cache, 1, 1),
        Poll::Ready(None)
    ));
}

#[test]
fn early_video_classification_reuses_the_lookup_but_never_a_stale_result() {
    let (ctx, file, cache) = fixture();
    classify(&ctx, &file);
    assert!(poll_cached_thumbnail(&ctx, &file, &cache, 1, 2).is_pending());
    set_status(&ctx, &file, Status::Video);
    wait_for_cache(&ctx);
    for (generation, epoch) in [(2, 2), (1, 3)] {
        assert!(matches!(
            poll_cached_thumbnail(&ctx, &file, &cache, generation, epoch),
            Poll::Ready(None)
        ));
    }
    assert!(matches!(
        poll_cached_thumbnail(&ctx, &file, &cache, 1, 2),
        Poll::Ready(Some(_))
    ));
}

#[test]
fn switching_files_or_confirming_typescript_discards_an_outstanding_lookup() {
    let (ctx, file, cache) = fixture();
    for switched in [true, false] {
        classify(&ctx, &file);
        assert!(poll_cached_thumbnail(&ctx, &file, &cache, 1, 0).is_pending());
        if switched {
            retain_selection(&ctx, Some(std::path::Path::new("other.ts")));
        } else {
            set_status(&ctx, &file, Status::Text);
        }
        assert!(matches!(
            poll_cached_thumbnail(&ctx, &file, &cache, 1, 0),
            Poll::Ready(None)
        ));
    }
}

#[test]
fn stale_row_is_a_single_miss_until_selection_or_file_changes() {
    let (ctx, mut file, cache) = fixture();
    file.modified += 1;
    classify(&ctx, &file);
    assert!(poll_cached_thumbnail(&ctx, &file, &cache, 1, 0).is_pending());
    wait_for_cache(&ctx);
    for _ in 0..2 {
        assert!(matches!(
            poll_cached_thumbnail(&ctx, &file, &cache, 1, 0),
            Poll::Ready(None)
        ));
    }
    assert_eq!(classify(&ctx, &file), Some(Status::Loading));
    assert!(!crate::workers::thumbnail::is_known_failure(&file.path));
    invalidate(&ctx, &file.path);
    classify(&ctx, &file);
    assert!(poll_cached_thumbnail(&ctx, &file, &cache, 1, 0).is_pending());
}
