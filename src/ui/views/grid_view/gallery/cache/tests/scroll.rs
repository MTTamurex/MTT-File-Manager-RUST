use super::*;

fn unmeasured(count: usize) -> Cache {
    Cache {
        hints: hints::Hints::new(count),
        ..square_items(count)
    }
}

fn frame(ui: &egui::Ui, cache: &mut Cache, top: f32, height: f32) -> Arc<Gallery> {
    let visible = cache.gallery.visible(top, top + height);
    let needed = cache.gallery.required_range(SIZING, visible.clone());
    cache.viewport.visible = visible;
    let Poll::Ready(gallery) = cache.frame(ui, needed, false, |_| true) else {
        panic!("scrolling must keep the scrollbar active");
    };
    gallery
}

#[test]
fn scrolling_preserves_measured_rows_and_never_paints_or_hits_an_unknown_row() {
    let ctx = egui::Context::default();
    let mut cache = unmeasured(300);
    let _ = ctx.run_ui(Default::default(), |ui| {
        // Start with two rows of genuine square images.
        cache.refresh(SIZING, 0.0, 200.0, |i| (i < 6).then_some(1.0));
        let first = frame(ui, &mut cache, 0.0, 200.0);
        assert!(first.can_paint(5));
        let y = first.rects[3].top();
        let next = frame(ui, &mut cache, y, 200.0);
        assert!(next.can_paint(3));
        assert!(!next.can_paint(6));
        assert_eq!(next.hits(next.rects[3]), [3].into_iter().collect());
        assert!(next.hits(next.rects[6]).is_empty());
        cache.measure(SIZING, y, 200.0, |i| (i == 6).then_some(1.5));
        assert!(cache.measurements_ready(ui, false, true, |_| true));
        cache.apply_measurements(SIZING);
        let partial = frame(ui, &mut cache, y, 200.0);
        assert_eq!(partial.rects[3..6], first.rects[3..6]);
        assert!(!partial.can_paint(6));
        cache.refresh(SIZING, y, 200.0, |i| (i >= 7).then_some(1.5));
        let ready = frame(ui, &mut cache, y, 200.0);
        assert!(ready.can_paint(6));
        assert_eq!(ready.hits(ready.rects[6]), [6].into_iter().collect());
        assert_eq!(ready.rects[3..6], first.rects[3..6]);
        assert_ne!(ready.rects[6], first.rects[6]);
    });
}

#[test]
fn continuous_motion_reveals_complete_rows_as_their_headers_arrive() {
    let ctx = egui::Context::default();
    let mut cache = unmeasured(300);
    for (time, first, measured) in [(0.0, 0, 6), (0.1, 3, 8), (0.2, 3, 9), (3.3, 6, 12)] {
        let input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            let y = cache.gallery.rects[first].top();
            let height = if time == 0.0 { 200.0 } else { 320.0 };
            cache.refresh(SIZING, y, height, |i| (i < measured).then_some(1.0));
            let gallery = frame(ui, &mut cache, y, height);
            for pos in gallery.visible(y, y + height) {
                assert_eq!(gallery.can_paint(pos), pos < measured / 3 * 3);
            }
        });
    }
}

#[test]
fn a_long_jump_never_exposes_the_estimated_rows_or_reuses_an_old_timeout() {
    let ctx = egui::Context::default();
    let mut cache = unmeasured(1436);
    let y = cache.gallery.rects[960].top() + 2.0;
    for time in [0.0, 2.9, 3.2, 3.4] {
        let input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            if time == 0.0 {
                let waiting = frame(ui, &mut cache, 0.0, 300.0);
                assert!(!waiting.can_paint(0));
                return;
            }
            if time == 3.4 {
                cache.refresh(SIZING, y, 300.0, |i| (i >= 960).then_some(2.0));
            }
            let gallery = frame(ui, &mut cache, y, 300.0);
            for pos in gallery.visible(y, y + 300.0) {
                assert_eq!(gallery.can_paint(pos), time == 3.4);
                if gallery.can_paint(pos) {
                    let image = gallery.rects[pos].size() - SIZING.trim;
                    assert!((image.x / image.y - 2.0).abs() < 0.001);
                }
            }
        });
    }
}

#[test]
fn staggered_headers_above_a_jump_do_not_walk_the_anchor_backwards() {
    let mut cache = unmeasured(1436);
    let item = 960;
    let mut y = cache.gallery.rects[item].top() + 2.0;
    let height = 500.0;
    for index in (item - 9..item).rev() {
        let anchor = cache.measurement_anchor(y, height, None).unwrap();
        assert!(cache.refresh(SIZING, y, height, |i| (i == index).then_some(2.0)));
        y = anchor.scroll(&cache.gallery, height);
        assert_eq!(cache.gallery.rects[item].top() + 2.0, y);
    }
    let other = 570;
    y = cache.gallery.rects[other].top() + 5.0;
    assert!(matches!(
        cache.measurement_anchor(y, height, None),
        Some(Anchor::Item { position, .. }) if position == other
    ));
}

#[test]
fn scrolling_up_from_a_jump_keeps_the_columns_of_rows_already_on_screen() {
    let ctx = egui::Context::default();
    let mut cache = unmeasured(300);
    let _ = ctx.run_ui(Default::default(), |ui| {
        let height = 320.0;
        let mut y = cache.gallery.rects[150].top() + 1.0;
        cache.refresh(SIZING, y, height, |i| (i >= 150).then_some(1.5));
        let first = frame(ui, &mut cache, y, height);
        assert!(first.can_paint(150));
        for index in (144..150).rev() {
            let anchor = cache.measurement_anchor(y, height, None).unwrap();
            cache.refresh(SIZING, y, height, |i| (i == index).then_some(1.5));
            y = anchor.scroll(&cache.gallery, height);
            let next = frame(ui, &mut cache, y, height);
            for pos in 150..156 {
                assert!(next.can_paint(pos));
                assert_eq!(next.rects[pos].x_range(), first.rects[pos].x_range());
            }
        }
        let above = cache.gallery.rects[146].top();
        let ready = frame(ui, &mut cache, above, height);
        for pos in 146..150 {
            assert!(ready.can_paint(pos));
            let image = ready.rects[pos].size() - SIZING.trim;
            assert!((image.x / image.y - 1.5).abs() < 0.001);
        }
    });
}

#[test]
fn simultaneous_measurements_on_both_sides_preserve_reverse_packed_rows() {
    let ctx = egui::Context::default();
    let mut cache = unmeasured(60);
    let _ = ctx.run_ui(Default::default(), |ui| {
        let y = cache.gallery.rects[30].top();
        cache.refresh(SIZING, y, 220.0, |i| (30..36).contains(&i).then_some(1.0));
        frame(ui, &mut cache, y, 220.0);

        // These six files break into two rows of three when scrolling up.
        // Repacking from the top would put four on the first row.
        let above = cache.gallery.rects[24].top();
        let ratios = [1.0, 1.0, 0.625, 0.625, 1.0, 1.5];
        cache.refresh(SIZING, above, 340.0, |i| {
            ratios.get(i.checked_sub(24)?).copied()
        });
        let above = cache.gallery.rects[24].top();
        let shown = frame(ui, &mut cache, above, 340.0);
        assert!(shown.can_paint(24));
        assert_eq!(shown.rects[27].left(), SIZING.gap);

        cache.refresh(SIZING, above, 340.0, |i| {
            matches!(i, 23 | 36).then_some(2.0)
        });
        for pos in 24..33 {
            assert_eq!(
                cache.gallery.rects[pos].x_range(),
                shown.rects[pos].x_range()
            );
        }
    });
}

#[test]
fn scrolling_up_extends_the_painted_area_only_by_complete_rows() {
    let ctx = egui::Context::default();
    let mut cache = unmeasured(300);
    let _ = ctx.run_ui(Default::default(), |ui| {
        let y = cache.gallery.rects[150].top();
        cache.refresh(SIZING, y, 320.0, |i| (i >= 150).then_some(1.0));
        let first = frame(ui, &mut cache, y, 320.0);
        assert!(first.can_paint(150));
        let above = first.rects[144].top();
        cache.refresh(SIZING, above, 320.0, |i| (i >= 146).then_some(1.0));
        let next = frame(ui, &mut cache, above, 320.0);
        assert!(next.hits(next.rects[146]).is_empty());
        assert!((147..153).all(|i| next.can_paint(i)));
    });
}

#[test]
fn a_stalled_source_can_fall_back_without_further_wheel_input() {
    let ctx = egui::Context::default();
    let mut cache = unmeasured(300);
    let y = cache.gallery.rects[120].top();
    cache.refresh(SIZING, y, 200.0, |i| (i != 120).then_some(1.0));
    for time in [0.0, 0.4, 3.1] {
        let input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            let gallery = frame(ui, &mut cache, y, 200.0);
            assert_eq!(gallery.can_paint(120), time == 3.1);
        });
    }
}

#[test]
fn late_video_dimensions_do_not_rearrange_a_row_after_the_timeout() {
    let ctx = egui::Context::default();
    let mut cache = unmeasured(90);
    let mut shown = None;
    for time in [0.0, 3.1, 3.2, 3.3] {
        let input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            cache.refresh(SIZING, 0.0, 250.0, |i| match i {
                1 => (time == 3.2).then_some(2.0),
                4 => (time == 3.3).then_some(1.5),
                _ => Some(1.0),
            });
            let gallery = frame(ui, &mut cache, 0.0, 250.0);
            if time == 0.0 {
                assert!(!gallery.can_paint(1));
                return;
            }
            assert!(gallery.can_paint(1) && gallery.can_paint(4));
            let rows = &gallery.rects[..6];
            assert_eq!(shown.get_or_insert_with(|| rows.to_vec()).as_slice(), rows);
        });
    }
    // After leaving the screen, the next visit should use both actual sizes.
    let _ = ctx.run_ui(Default::default(), |ui| {
        cache.refresh(SIZING, 260.0, 250.0, |i| (i >= 6).then_some(1.0));
        frame(ui, &mut cache, 260.0, 250.0);
        cache.refresh(SIZING, 0.0, 250.0, |_| None);
        let gallery = frame(ui, &mut cache, 0.0, 250.0);
        for (pos, ratio) in [(1, 2.0), (4, 1.5)] {
            let image = gallery.rects[pos].size() - SIZING.trim;
            assert!((image.x / image.y - ratio).abs() < 0.001);
        }
    });
}
