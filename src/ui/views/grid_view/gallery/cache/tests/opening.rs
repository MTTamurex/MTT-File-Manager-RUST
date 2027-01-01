use super::*;
use crate::infrastructure::disk_cache::ThumbnailDiskCache;
use std::collections::HashMap;
use std::time::{Duration, UNIX_EPOCH};

fn open(
    ui: &egui::Ui,
    cache: &mut Cache,
    listing: Listing,
    items: &[FileEntry],
    projection: &Arc<GroupProjection>,
) {
    cache.project(
        listing,
        items,
        projection,
        &Default::default(),
        Some(ui.input(|i| i.time)),
    );
    Arc::make_mut(&mut cache.gallery).arrange(SIZING, &cache.ratios);
}

#[test]
fn first_paint_uses_saved_aspects_before_pixels_or_the_scroll_delay() {
    let ctx = egui::Context::default();
    let disk = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
    let mut item = FileEntry::from_path("image.jpg".into(), false);
    item.modified = 42;
    disk.put(
        &item.path,
        UNIX_EPOCH + Duration::from_secs(item.modified),
        128,
        &[255; 32],
        4,
        2,
    )
    .unwrap();
    let items = vec![item; 30_000];
    let listing = listing(items.len());
    let projection = Arc::default();
    let epochs = HashMap::new();
    let mut cache = Cache::default();
    let viewport = 250.0;
    let _ = ctx.run_ui(Default::default(), |ui| {
        open(ui, &mut cache, listing, &items, &projection);
        let visible = cache.gallery.visible(0.0, viewport);
        cache
            .hints
            .request(&ctx, &items, &epochs, &disk, visible.clone());
        assert!(cache.frame(ui, visible, false, |_| true).is_pending());
    });
    cache.hints.wait_for_batch();
    let _ = ctx.run_ui(Default::default(), |ui| {
        cache.hints.receive(&items, &epochs);
        cache.measure(SIZING, 0.0, viewport, |_| None);
        assert!(cache.measurements_ready(ui, false, false, |_| true));
        cache.apply_measurements(SIZING);
        let visible = cache.gallery.visible(0.0, viewport);
        let Poll::Ready(frame) = cache.frame(ui, visible.clone(), false, |_| true) else {
            panic!("offscreen files must not hold up the first paint");
        };
        for rect in &frame.rects[visible] {
            let image = rect.size() - SIZING.trim;
            assert!((image.x / image.y - 2.0).abs() < 0.001);
        }

        // A final sort can replace the streamed projection before a single
        // texture has arrived. The visible files are still the same versions.
        open(ui, &mut cache, listing, &items, &Arc::default());
        cache
            .hints
            .restore(&items, &epochs, cache.gallery.visible(0.0, viewport));
        cache.hints.receive(&items, &epochs);
        cache.refresh(SIZING, 0.0, viewport, |_| None);
        let visible = frame.visible(0.0, viewport);
        assert_eq!(cache.gallery.rects[visible.clone()], frame.rects[visible]);
    });
}

#[test]
fn cold_gallery_uses_image_and_video_headers_before_thumbnail_decoding() {
    let dir = tempfile::tempdir().unwrap();
    let photo = dir.path().join("portrait.jpg");
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
        .encode_image(&image::RgbImage::new(80, 60))
        .unwrap();
    // EXIF orientation 6: the encoded landscape is displayed as a portrait.
    let mut oriented = b"\xff\xd8\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
    oriented.extend_from_slice(&jpeg[2..]);
    std::fs::write(&photo, oriented).unwrap();
    let clip = dir.path().join("clip.mkv");
    // A single Matroska video track, 1920 x 1080. There are no frames to decode.
    std::fs::write(
        &clip,
        [
            0x1a, 0x45, 0xdf, 0xa3, 0x80, 0x18, 0x53, 0x80, 0x67, 0x94, 0x16, 0x54, 0xae, 0x6b,
            0x8f, 0xae, 0x8d, 0x83, 0x81, 0x01, 0xe0, 0x88, 0xb0, 0x82, 0x07, 0x80, 0xba, 0x82,
            0x04, 0x38,
        ],
    )
    .unwrap();
    let items = [photo, clip].map(|path| FileEntry::from_path(path, false));
    let ctx = egui::Context::default();
    let disk = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
    let projection = Arc::default();
    let mut cache = Cache::default();
    let epochs = HashMap::new();
    let _ = ctx.run_ui(Default::default(), |ui| {
        open(ui, &mut cache, listing(items.len()), &items, &projection);
        cache.hints.request(&ctx, &items, &epochs, &disk, 0..2);
        assert!(cache.frame(ui, 0..2, false, |_| true).is_pending());
    });
    cache.hints.wait_for_batch();
    cache.hints.receive(&items, &epochs);
    let dimensions = crate::app::column_state::DimensionCache::default();
    cache
        .hints
        .request_originals(&ctx, &dimensions, &items, &epochs, 0..2);
    cache.hints.wait_for_batch();
    assert_eq!(dimensions.peek(&items[0]), Some([80, 60]));
    assert_eq!(dimensions.peek(&items[1]), Some([1920, 1080]));
    let _ = ctx.run_ui(Default::default(), |ui| {
        cache.hints.receive(&items, &epochs);
        cache.refresh(SIZING, 0.0, 300.0, |_| None);
        assert!(cache.frame(ui, 0..2, false, |_| true).is_ready());
    });
    assert_eq!(cache.ratios, [0.75, 16.0 / 9.0]);
    let first = cache.gallery.clone();
    assert!(!cache.refresh(SIZING, 0.0, 300.0, |i| Some([0.75, 512.0 / 288.0][i])));
    assert!(Arc::ptr_eq(&first, &cache.gallery));
}

#[test]
fn cache_misses_wait_for_visible_decodes_but_real_squares_and_failures_are_ready() {
    let ctx = egui::Context::default();
    let mut item = FileEntry::from_path("image.jpg".into(), false);
    item.modified = 42;
    let items = vec![item; 30];
    let disk = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
    let projection = Arc::default();
    let mut cache = Cache::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        open(ui, &mut cache, listing(items.len()), &items, &projection);
        let epochs = HashMap::new();
        cache.hints.request(&ctx, &items, &epochs, &disk, 0..3);
        cache.hints.wait_for_batch();
        cache.hints.receive(&items, &epochs);
        cache.measure(SIZING, 0.0, 100.0, |i| (i == 0).then_some(1.0));
        assert!(cache.frame(ui, 0..3, false, |i| i != 2).is_pending());
        assert!(cache.refresh(SIZING, 0.0, 100.0, |i| (i == 1).then_some(1.5)));
        assert!(cache.frame(ui, 0..3, false, |i| i != 2).is_ready());
        assert!(cache.frame(ui, 3..6, false, |_| true).is_ready());
    });
}

#[test]
fn only_confirmed_local_media_can_hold_the_first_screen_after_a_cache_miss() {
    use crate::domain::file_entry::SyncStatus;
    use crate::ui::preview_panel::ts_preview::{self, Status};

    let ctx = egui::Context::default();
    let disk = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
    let mut items = ["source.ts", "photo.jpg", "music.mp3", "clip.ts"].map(|name| {
        let mut item = FileEntry::from_path(name.into(), false);
        item.modified = 42;
        item
    });
    items[1].sync_status = SyncStatus::CloudOnly;
    ts_preview::set_status(&ctx, &items[0], Status::Text);
    ts_preview::set_status(&ctx, &items[3], Status::Video);
    let mut cache = Cache::default();
    let epochs = HashMap::new();
    let _ = ctx.run_ui(Default::default(), |ui| {
        open(ui, &mut cache, listing(4), &items, &Arc::default());
        for (i, item) in items.iter().enumerate() {
            cache.hints.observe_visible(&ctx, item, i);
        }
        cache.hints.request(&ctx, &items, &epochs, &disk, 0..4);
        cache.hints.wait_for_batch();
        cache.hints.receive(&items, &epochs);
        cache
            .hints
            .request_originals(&ctx, &Default::default(), &items, &epochs, 0..3);
        assert!((0..3).all(|index| !cache.hints.needs_ratio(index)));
        assert!(cache.frame(ui, 0..4, false, |_| true).is_pending());
        cache.refresh(SIZING, 0.0, 250.0, |i| (i == 3).then_some(1.5));
        assert!(cache.frame(ui, 0..4, false, |_| true).is_ready());
    });
}

#[test]
fn a_measured_group_and_a_restored_tab_are_visible_immediately() {
    use crate::application::grouping::{GroupSection, NameGroup};

    let ctx = egui::Context::default();
    let items = vec![FileEntry::from_path("image.jpg".into(), false); 6];
    let projection = Arc::new(GroupProjection {
        sections: vec![
            GroupSection {
                key: GroupKey::Name(NameGroup::QToZ),
                item_indices: [3, 4, 5].into(),
            },
            GroupSection {
                key: GroupKey::Name(NameGroup::AToH),
                item_indices: [0, 1, 2].into(),
            },
        ],
    });
    let mut cache = Cache::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        let mut listing = listing(items.len());
        open(ui, &mut cache, listing, &items, &projection);
        assert!(cache.frame(ui, 0..3, false, |_| true).is_pending());
        cache.hide();
        listing.generation += 1;
        open(ui, &mut cache, listing, &items, &projection);
        assert!(cache.frame(ui, 0..3, false, |_| true).is_pending());
        cache.refresh(SIZING, 0.0, 100.0, |i| (i >= 3).then_some(0.75));
        assert!(cache.frame(ui, 0..3, false, |_| true).is_ready());

        cache.hide();
        listing.generation += 1;
        open(ui, &mut cache, listing, &items, &projection);
        assert_eq!(cache.ratios[3], 0.75);
        let Poll::Ready(restored) = cache.frame(ui, 0..3, false, |_| true) else {
            panic!("the measured tab should be ready");
        };
        assert!((0..3).all(|pos| restored.can_paint(pos)));
        assert!(cache.hints.needs_ratio(0));
    });
}

#[test]
fn the_next_portrait_can_still_join_the_last_visible_row() {
    let items = vec![FileEntry::from_path("photo.png".into(), false); 6];
    let ctx = egui::Context::default();
    let mut cache = Cache::default();
    let projection = Arc::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        open(ui, &mut cache, listing(items.len()), &items, &projection);
        cache.refresh(SIZING, 0.0, 100.0, |i| (i < 2).then_some(1.35));
        let visible = cache.gallery.visible(0.0, 100.0);
        assert_eq!(visible, 0..2);
        let needed = cache.gallery.required_range(SIZING, visible);
        assert!(cache.frame(ui, needed, false, |_| true).is_pending());
        cache.refresh(SIZING, 0.0, 100.0, |i| (i == 2).then_some(0.65));
        let visible = cache.gallery.visible(0.0, 100.0);
        assert_eq!(visible, 0..3);
        let needed = cache.gallery.required_range(SIZING, visible);
        assert!(cache.frame(ui, needed, false, |_| true).is_ready());
    });
}

#[test]
fn a_slow_first_video_does_not_publish_a_grid_of_unknown_squares() {
    let ctx = egui::Context::default();
    let items = [
        FileEntry::from_path("clip.mp4".into(), false),
        FileEntry::from_path("portrait.jpg".into(), false),
        FileEntry::from_path("landscape.png".into(), false),
    ];
    let projection = Arc::default();
    let mut cache = Cache::default();
    for time in [0.0, 0.35, 0.4, 0.5] {
        let input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            if time == 0.0 {
                open(ui, &mut cache, listing(items.len()), &items, &projection);
            }
            let aspects = [16.0 / 9.0, 0.75, 1.5];
            cache.measure(SIZING, 0.0, 300.0, |i| {
                (time >= 0.5 || (i != 0 && time >= 0.4)).then_some(aspects[i])
            });
            if cache.measurements_ready(ui, false, false, |_| true) {
                cache.apply_measurements(SIZING);
            }
            let frame = cache.frame(ui, 0..items.len(), false, |_| true);
            if time < 0.5 {
                assert!(frame.is_pending(), "provisional grid painted at {time}s");
            } else {
                let mut expected = Gallery::project(items.len(), &projection, &Default::default());
                expected.arrange(SIZING, &aspects);
                assert_eq!(frame.map(|g| g.rects.clone()), Poll::Ready(expected.rects));
            }
        });
    }
}

#[test]
fn a_complete_streamed_prefix_can_be_replaced_by_different_first_rows() {
    let ctx = egui::Context::default();
    let sorted = [
        FileEntry::from_path("photo.png".into(), false),
        FileEntry::from_path("clip.mp4".into(), false),
    ];
    let mut cache = Cache::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        open(ui, &mut cache, listing(1), &sorted[1..], &Arc::default());
        cache.refresh(SIZING, 0.0, 250.0, |_| Some(2.0));
        assert!(cache.frame(ui, 0..1, true, |_| true).is_pending());
        open(ui, &mut cache, listing(2), &sorted, &Arc::default());
        cache.refresh(SIZING, 0.0, 250.0, |i| (i == 1).then_some(2.0));
        assert!(cache.frame(ui, 0..2, false, |_| true).is_pending());
        cache.refresh(SIZING, 0.0, 250.0, |i| (i == 0).then_some(0.5));
        assert!(cache.frame(ui, 0..2, false, |_| true).is_ready());
        assert_eq!(cache.ratios, [0.5, 2.0]);
    });
}

#[test]
fn streaming_does_not_extend_the_deadline_or_hide_an_already_visible_listing() {
    let ctx = egui::Context::default();
    let items = vec![FileEntry::from_path("clip.mp4".into(), false); 30];
    let mut cache = Cache::default();
    for (time, count, waiting) in [
        (0.0, 10, true),
        (0.2, 20, true),
        (0.31, 25, true),
        (3.01, 28, false),
        (3.02, 30, false),
    ] {
        let input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            open(
                ui,
                &mut cache,
                listing(count),
                &items[..count],
                &Arc::default(),
            );
            assert_eq!(cache.frame(ui, 0..3, true, |_| true).is_pending(), waiting);
        });
    }
}
