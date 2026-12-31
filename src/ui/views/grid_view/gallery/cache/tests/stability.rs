use super::*;

fn listing(count: usize) -> Listing {
    Listing {
        generation: 1,
        count,
        thumbnails: true,
        previews: true,
        folder_ratio: 1.0,
    }
}

#[test]
fn returning_through_another_gallery_or_a_regular_grid_reuses_the_measured_rows() {
    let items = vec![FileEntry::from_path("image.jpg".into(), false); 300];
    let mut cache = Cache::default();
    let a = Arc::new(GroupProjection::default());
    let b = Arc::new(GroupProjection::default());
    let mut listing = listing(items.len());
    let collapsed = Default::default();
    cache.project(listing, &items, &a, &collapsed);
    cache.ratios.fill(16.0 / 9.0);
    Arc::make_mut(&mut cache.gallery).arrange(SIZING, &cache.ratios);
    let selected = cache.gallery.item_rect(155).unwrap();
    let y = selected.top() - 20.0;
    let visible = cache.gallery.visible(y, y + 300.0);
    for hide in [false, true, false] {
        if hide {
            cache.hide();
        } else {
            cache.project(listing, &items, &b, &collapsed);
            cache.ratios.fill(0.6);
        }
        // Inner panel tabs receive a new worker generation on activation.
        listing.generation += 1;
        cache.project(listing, &items, &a, &collapsed);
        Arc::make_mut(&mut cache.gallery).arrange(SIZING, &cache.ratios);
        assert_eq!(cache.gallery.item_rect(155), Some(selected));
        assert_eq!(cache.gallery.visible(y, y + 300.0), visible);
    }
    cache.hide();
    listing.thumbnails = false;
    cache.project(listing, &items, &a, &collapsed);
    assert_eq!(cache.ratios[155], 1.0);
}

#[test]
fn a_restored_selection_is_revealed_once_and_survives_late_measurements() {
    let ctx = egui::Context::default();
    let mut cache = square_items(300);
    let viewport = 300.0;
    let focus = Some(155);
    let mut requested = true;
    let _ = ctx.run_ui(Default::default(), |ui| {
        let mut scroll = VerticalScroll::new(ui, View::Grid, 2, 800.0, true);
        cache
            .gallery
            .reveal_requested(&mut requested, focus, &mut scroll, viewport);
        assert!(!requested);
        let y = scroll.visual();
        let rect = cache.gallery.item_rect(155).unwrap();
        assert!(rect.top() >= y && rect.bottom() <= y + viewport);
        let anchor = Anchor::capture(&cache.gallery, y, viewport, focus);
        assert!(matches!(anchor, Some(Anchor::Focus { .. })));
        assert!(cache.refresh(SIZING, y, viewport, |_| Some(2.0)));
        let rect = cache.gallery.item_rect(155).unwrap();
        assert!(rect.bottom() > y + viewport);
        let mut last = y;
        cache
            .gallery
            .restore_anchor(anchor, &mut scroll, &mut last, y, viewport);
        assert!(rect.top() >= scroll.visual() && rect.bottom() <= scroll.visual() + viewport);

        let mut away = VerticalScroll::new(ui, View::Grid, 2, 800.0, true);
        cache
            .gallery
            .reveal_requested(&mut requested, focus, &mut away, viewport);
        assert_eq!(away.target(), 800.0);
        assert!(!matches!(
            Anchor::capture(&cache.gallery, away.target(), viewport, focus),
            Some(Anchor::Focus { .. })
        ));
    });
}

#[test]
fn clearing_a_local_filter_keeps_the_result_visible_during_the_first_reflow() {
    let items: Vec<_> = (0..90)
        .map(|i| FileEntry::from_path(format!("image-{i:03}.jpg").into(), false))
        .collect();
    let filtered = crate::application::sorting::filter_items_opt(&items, "image-008").unwrap();
    let selected = &filtered[0].path;
    let ctx = egui::Context::default();
    let viewport = 300.0;
    let mut cache = Cache::default();
    let mut offset = 0.0;
    let mut last = 0.0;
    let mut last_scroll = std::time::Instant::now();
    for rows in [&filtered, &items] {
        let projection = Arc::new(GroupProjection::default());
        assert!(cache.project(listing(rows.len()), rows, &projection, &Default::default()));
        Arc::make_mut(&mut cache.gallery).arrange(SIZING, &cache.ratios);
        let focus = rows.iter().position(|item| item.path == *selected).unwrap();
        let mut reveal = rows.len() == items.len();
        let _ = ctx.run_ui(Default::default(), |ui| {
            // Clearing a filter changes the projection within the same generation.
            let mut scroll = VerticalScroll::new(ui, View::Grid, 1, offset, true);
            cache
                .gallery
                .reveal_requested(&mut reveal, Some(focus), &mut scroll, viewport);
            if rows.len() == items.len() {
                assert_eq!(focus, 8);
                let (y, span) = scroll.measurement_range(ui, viewport);
                let anchor = Anchor::capture(&cache.gallery, y, viewport, Some(focus));
                assert!(cache.refresh(SIZING, span.start, span.end - span.start, |_| Some(2.0)));
                cache
                    .gallery
                    .restore_anchor(anchor, &mut scroll, &mut last, y, viewport);
            }
            let (painted, _) = scroll.finish(ui, &mut offset, &mut last, &mut last_scroll);
            let rect = cache.gallery.item_rect(focus).unwrap();
            assert!(rect.top() >= offset && rect.bottom() <= offset + viewport);
            assert!(rect.top() >= painted && rect.bottom() <= painted + viewport);
        });
    }
}

#[test]
fn staggered_results_publish_one_layout_after_scroll_and_visible_loads_settle() {
    let ctx = egui::Context::default();
    let mut cache = square_items(90);
    let before = cache.gallery.clone();
    let mut commits = 0;
    for (time, moving, loading, arrival) in [
        (0.00, true, true, Some(19)),
        (0.20, true, true, Some(13)),
        (0.40, true, true, None),
        (0.41, false, true, None),
        (0.45, false, true, Some(17)),
        (0.50, false, false, None),
        (0.60, false, false, None),
        (0.90, false, false, None),
    ] {
        let input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            cache.measure(SIZING, 640.0, 310.0, |i| {
                (Some(i) == arrival).then_some(2.0)
            });
            if cache.pending.ready(ui, false, moving, || loading) {
                assert!(cache.apply_measurements(SIZING));
                commits += 1;
            }
        });
        if time < 0.60 {
            assert!(Arc::ptr_eq(&before, &cache.gallery));
        } else {
            assert_eq!(commits, 1);
        }
    }
    let mut expected = Gallery::project(90, &Default::default(), &Default::default());
    let mut ratios = vec![1.0; 90];
    for i in [13, 17, 19] {
        ratios[i] = 2.0;
    }
    expected.arrange(SIZING, &ratios);
    assert_eq!(cache.gallery.rects, expected.rects);
}

#[test]
fn a_stalled_thumbnail_does_not_block_the_layout_or_require_more_wheel_input() {
    let ctx = egui::Context::default();
    let mut cache = square_items(30);
    for time in [0.0, 0.15, 0.35] {
        let input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            cache.measure(SIZING, 0.0, 300.0, |i| (i == 1).then_some(2.0));
            assert_eq!(cache.pending.ready(ui, false, false, || true), time == 0.35);
        });
        if time < 0.35 {
            assert!(
                output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                    <= crate::app::state::THUMBNAIL_SCROLL_SETTLING_DURATION
            );
        }
    }
}

#[test]
fn warming_rows_below_the_viewport_respects_the_last_visible_row_break() {
    let mut cache = square_items(90);
    let bottom = 250.0;
    let visible = cache.gallery.visible(0.0, bottom);
    let first_hidden = visible.end;
    let painted = cache.gallery.rects[visible.clone()].to_vec();
    cache.measure(SIZING, 0.0, bottom, |i| {
        (i == first_hidden + 1).then_some(2.0)
    });
    assert!(cache.changes_below(bottom));
    assert!(cache.apply_measurements(SIZING));
    assert_eq!(cache.gallery.rects[visible], painted);

    cache.measure(SIZING, 0.0, bottom, |i| (i == first_hidden).then_some(0.6));
    assert!(!cache.changes_below(bottom));
}

#[test]
fn a_zoomed_selection_keeps_the_visible_portion_of_a_tall_card() {
    let cache = square_items(90);
    let height = 70.0;
    let y = cache.gallery.rects[12].top() + 30.0;
    let anchor = Anchor::capture(&cache.gallery, y, height, Some(13)).unwrap();
    assert!(matches!(anchor, Anchor::Focus { .. }));
    assert_eq!(anchor.scroll(&cache.gallery, height), y);
}
