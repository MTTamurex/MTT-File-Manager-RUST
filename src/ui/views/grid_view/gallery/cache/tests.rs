use super::*;
use eframe::egui::vec2;

mod dual_panel;

const SIZING: Sizing = Sizing {
    width: 320.0,
    gap: 2.0,
    trim: egui::Vec2::new(4.0, 24.0),
    target: 100.0,
};

fn square_items(count: usize) -> Cache {
    let mut gallery = Gallery::project(count, &GroupProjection::default(), &Default::default());
    let ratios = vec![1.0; count];
    gallery.arrange(SIZING, &ratios);
    Cache {
        ratios,
        sizing: Some(SIZING),
        gallery: Arc::new(gallery),
        ..Default::default()
    }
}

#[test]
fn late_thumbnails_only_consult_nearby_items_and_survive_eviction() {
    let mut cache = square_items(30_000);
    let scroll = cache.gallery.rects[15_000].top() + 5.0;
    let mut lookups = 0;
    let before = cache.gallery.clone();
    assert!(cache.refresh(SIZING, scroll, 250.0, |index| {
        lookups += 1;
        assert!(index.abs_diff(15_000) < 20);
        (index == 15_001).then(|| aspect([1920, 1080]))
    }));
    assert!(lookups <= 24);
    assert_ne!(before.rects[15_001], cache.gallery.rects[15_001]);
    let loaded = cache.gallery.clone();
    assert!(!cache.refresh(SIZING, scroll, 250.0, |_| None));
    assert!(
        !cache.refresh(SIZING, scroll, 250.0, |index| (index == 15_001)
            .then(|| aspect([512, 289])))
    );
    assert!(Arc::ptr_eq(&loaded, &cache.gallery));
    assert!(
        cache.refresh(SIZING, scroll, 250.0, |index| (index == 15_000)
            .then(|| aspect([1080, 1920])))
    );
    assert_eq!(cache.ratios[15_001], 16.0 / 9.0);
    assert_eq!(cache.ratios[15_000], 9.0 / 16.0);
}

#[test]
fn replacing_a_filtered_listing_with_the_same_count_resets_old_proportions() {
    let mut cache = Cache::default();
    let mut items = [
        FileEntry::from_path("folder".into(), true),
        FileEntry::from_path("image.jpg".into(), false),
        FileEntry::from_path("archive.zip".into(), true),
    ];
    let listing = Listing {
        generation: 1,
        count: items.len(),
        thumbnails: true,
        previews: true,
        folder_ratio: aspect([512, 346]),
    };
    let projection = Arc::new(GroupProjection::default());
    let collapsed = Default::default();
    assert!(cache.project(listing, &items, &projection, &collapsed));
    assert_eq!(cache.ratios, [listing.folder_ratio, 1.0, 1.0]);
    cache.ratios[1] = 0.5;
    assert!(!cache.project(listing, &items, &projection, &collapsed));
    assert_eq!(cache.ratios[1], 0.5);
    items.swap(0, 1);
    let rebuilt = Arc::new(GroupProjection::default());
    assert!(cache.project(listing, &items, &rebuilt, &collapsed));
    assert_eq!(cache.ratios, [1.0, listing.folder_ratio, 1.0]);
}

#[test]
fn late_landscapes_fill_rows_and_matching_uploads_skip_reflow() {
    let mut cache = square_items(18);
    for next in [1, 4, 2, 0, 5, 3] {
        assert!(cache.refresh(SIZING, 0.0, 250.0, |index| {
            (index == next).then_some(16.0 / 9.0)
        }));
    }
    for row in cache.gallery.rects[..6].as_chunks::<2>().0 {
        assert_eq!(row[0].top(), row[1].top());
        assert!((row[1].right() + SIZING.gap - SIZING.width).abs() < 0.001);
    }
    let loaded = cache.gallery.clone();
    assert!(!cache.refresh(SIZING, 0.0, 250.0, |index| {
        (index < 6).then_some(512.0 / 288.0)
    }));
    assert!(Arc::ptr_eq(&loaded, &cache.gallery));
}

#[test]
fn a_single_wheel_jump_measures_the_new_rows_in_the_input_frame() {
    let ctx = egui::Context::default();
    let mut cache = square_items(300);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            vec2(320.0, 250.0),
        )),
        events: vec![
            egui::Event::PointerMoved(egui::pos2(100.0, 100.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -200.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            },
        ],
        ..Default::default()
    };
    let _ = ctx.run_ui(input, |ui| {
        let viewport = ui.available_height();
        let mut y = 0.0;
        let max = cache.gallery.height - viewport;
        scroll::apply_scroll_input(ui, &mut y, max, true, false);
        assert_eq!(y, 0.0);
        scroll::apply_scroll_input(ui, &mut y, max, false, false);
        assert!(y > 3.0 * viewport);
        let first = cache.gallery.visible(y, y + viewport).start;
        assert!(cache.refresh(SIZING, y, viewport, |index| {
            (index == first).then_some(2.0)
        }));
        let image = cache.gallery.rects[first].size() - SIZING.trim;
        assert!((image.x / image.y - 2.0).abs() < 0.001);
    });
}

#[test]
fn a_reflow_keeps_the_first_visible_item_and_the_end_of_the_listing_in_view() {
    let mut cache = square_items(60);
    let viewport = 300.0;
    let scroll = cache.gallery.rects[30].top() + 6.0;
    let anchor = Anchor::capture(&cache.gallery, scroll, viewport, None).unwrap();
    let end = Anchor::capture(
        &cache.gallery,
        cache.gallery.height - viewport,
        viewport,
        None,
    )
    .unwrap();
    assert!(Anchor::capture(&cache.gallery, 0.0, viewport, None).is_none());
    assert!(cache.refresh(SIZING, scroll, viewport, |idx| (idx < 30).then_some(2.0)));
    assert_ne!(scroll, anchor.scroll(&cache.gallery, viewport));
    assert_eq!(
        anchor.scroll(&cache.gallery, viewport),
        cache.gallery.rects[30].top() + 6.0
    );
    assert_eq!(
        end.scroll(&cache.gallery, viewport) + viewport,
        cache.gallery.height
    );
    let resized = Sizing {
        width: 600.0,
        trim: vec2(6.0, 42.0),
        ..SIZING
    };
    Arc::make_mut(&mut cache.gallery).arrange(resized, &cache.ratios);
    assert_eq!(
        anchor.scroll(&cache.gallery, viewport),
        cache.gallery.rects[30].top() + 6.0
    );
    assert_eq!(
        end.scroll(&cache.gallery, viewport) + viewport,
        cache.gallery.height
    );
}

#[test]
fn a_keyboard_selection_stays_visible_as_the_preceding_rows_expand() {
    let mut cache = square_items(60);
    let viewport = 260.0;
    let focus = Anchor::capture(&cache.gallery, 0.0, viewport, Some(5)).unwrap();
    assert!(Anchor::capture(&cache.gallery, 0.0, viewport, Some(8)).is_none());
    assert!(cache.refresh(SIZING, 0.0, viewport, |idx| (idx < 5).then_some(3.0)));
    let rect = cache.gallery.item_rect(5).unwrap();
    assert!(rect.top() > viewport);
    let scroll = focus.scroll(&cache.gallery, viewport);
    assert!(rect.top() >= scroll && rect.bottom() <= scroll + viewport);
}
