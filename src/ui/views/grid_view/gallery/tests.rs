use super::*;
use crate::application::grouping::{GroupSection, NameGroup};
use crate::domain::grid_preferences::{GridPreferences, ThumbnailLayout};
use crate::ui::components::item_slot::layout::aspect_fit_rect;
use crate::ui::views::rectangle_selection::{
    collect_indices_in_rect, RectangleSelectionFrame, RectangleSelectionMetrics,
};
use egui::{pos2, vec2, Key};

fn sizing(width: f32) -> Sizing {
    Sizing {
        width,
        gap: 2.0,
        trim: vec2(4.0, 24.0),
        target: 100.0,
    }
}

fn layout(width: f32, ratios: &[f32]) -> Gallery {
    let mut gallery = Gallery::project(
        ratios.len(),
        &GroupProjection::default(),
        &Default::default(),
    );
    gallery.arrange(sizing(width), ratios);
    gallery
}

#[test]
fn folders_landscapes_and_portraits_fill_the_row_above_their_captions() {
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        let ratios = [512.0 / 346.0, 16.0 / 9.0, 9.0 / 16.0];
        for zoom in [128.0, 192.5, 256.0] {
            let grid = GridPreferences {
                layout: ThumbnailLayout::Gallery,
                show_file_sizes: true,
                show_folder_sizes: true,
                ..Default::default()
            };
            let layout = GridLayout::new(ui, zoom, grid, false);
            let sizing = Sizing::new(layout, 1080.0);
            assert_eq!(sizing.gap, 1.0);
            assert_eq!(sizing.target, zoom - 6.0);
            let mut gallery = Gallery::project(3, &GroupProjection::default(), &Default::default());
            gallery.arrange(sizing, &ratios);
            let mut next_x = sizing.gap;
            let mut previous_hover = Rect::NOTHING;
            for (idx, ratio) in ratios.into_iter().enumerate() {
                let card = gallery.item_rect(idx).unwrap();
                let inner = layout.content_rect(card);
                let (thumb, name) = if idx == 0 {
                    layout.folder(inner, false)
                } else {
                    layout.file(inner)
                };
                let fitted = aspect_fit_rect(vec2(ratio, 1.0), thumb);
                assert!((fitted.left() - next_x).abs() < 0.001);
                assert_eq!(card.top(), sizing.gap);
                assert!((fitted.height() - sizing.target).abs() < 0.001);
                assert!((fitted.width() - sizing.target * ratio).abs() < 0.001);
                assert!(name.top() > fitted.bottom());
                assert!(name.left() > fitted.left() && name.right() < fitted.right());
                assert!(card.contains_rect(layout.size_rect(name)));
                let selected = idx == 1;
                assert_eq!(layout.hover_scale(0.0, selected, card), 1.0);
                let scale = layout.hover_scale(1.0, selected, card);
                assert!(scale > 1.0);
                let hovered = Rect::from_center_size(fitted.center(), fitted.size() * scale);
                assert!(hovered.left() >= previous_hover.right() - 0.001);
                assert!(hovered.bottom() <= name.top());
                previous_hover = hovered;
                next_x = fitted.right() + sizing.gap;
            }
            assert!(next_x <= sizing.width);
        }
    });
}

#[test]
fn gallery_keeps_one_point_between_cards_and_clear_of_the_captions() {
    let _ = egui::Context::default().run_ui(Default::default(), |ui| {
        for show_file_sizes in [false, true] {
            let grid = GridPreferences {
                layout: ThumbnailLayout::Gallery,
                show_file_sizes,
                ..Default::default()
            };
            for zoom in [96.0, 128.5, 256.0, 512.0] {
                let layout = GridLayout::new(ui, zoom, grid, false);
                let sizing = Sizing::new(layout, 3.0 * zoom + 4.0);
                let mut gallery =
                    Gallery::project(7, &GroupProjection::default(), &Default::default());
                gallery.arrange(sizing, &[1.0; 7]);
                let slot = |i| layout.file(layout.content_rect(gallery.item_rect(i).unwrap()));
                let (first, name) = slot(0);
                let second = slot(1).0;
                let next_row = slot(3).0;
                assert_eq!(first.left(), 1.0);
                assert_eq!(second.left() - first.right(), 1.0);
                assert_eq!(slot(2).0.right(), sizing.width - 1.0);
                assert_eq!(name.top() - first.bottom(), 1.0);
                assert_eq!(next_row.top() - layout.size_rect(name).bottom(), 1.0);
                let gap = Rect::from_min_max(first.right_top(), second.left_bottom());
                assert!(gallery.hits(gap).is_empty());
                assert_eq!(gallery.hits(first), [0].into_iter().collect());
                assert_eq!(gallery.destination(Some(0), Key::ArrowDown, 500.0), Some(3));
            }
        }
    });
}

#[test]
fn complete_rows_fill_the_width_and_a_sparse_last_row_keeps_the_zoom() {
    for width in [890.0, 940.0] {
        let sizing = sizing(width);
        let gallery = layout(width, &[16.0 / 9.0; 16]);
        for row in gallery.rects[..15].as_chunks::<5>().0 {
            assert_eq!(row[0].left(), sizing.gap);
            assert_eq!(row[0].top(), row[4].top());
            assert!((row[4].right() + sizing.gap - width).abs() < 0.001);
            for card in row {
                let image = card.size() - sizing.trim;
                assert!((image.x / image.y - 16.0 / 9.0).abs() < 0.001);
            }
        }
        let last = gallery.rects[15];
        assert_eq!(last.left(), sizing.gap);
        assert!((last.height() - sizing.trim.y - sizing.target).abs() < 0.001);
    }
}

#[test]
fn resize_and_zoom_keep_extreme_aspects_in_bounds_and_rows_disjoint() {
    let ratios = [0.01, 10.0, 0.5, 4.0, 1.5, 1.0, 2.0, 100.0, 1.0, 1.0];
    let mut gallery = layout(800.0, &ratios);
    for width in [62.0, 99.5, 280.0, 320.5, 700.0, 1450.0] {
        for target in [92.0, 128.5, 252.0, 508.0] {
            let sizing = Sizing {
                target,
                ..sizing(width)
            };
            gallery.arrange(sizing, &ratios);
            let mut previous = Rect::NOTHING;
            for (&card, ratio) in gallery.rects.iter().zip(ratios) {
                assert!(card.is_positive() && card.is_finite());
                assert!(card.left() >= sizing.gap && card.right() <= width - sizing.gap + 0.001);
                assert!(card.bottom() <= gallery.height - sizing.gap + 0.001);
                if card.top() == previous.top() {
                    assert_eq!(card.bottom(), previous.bottom());
                    assert!(card.left() >= previous.right() + sizing.gap - 0.001);
                } else {
                    assert_eq!(card.left(), sizing.gap);
                    assert!(card.top() >= previous.bottom() + sizing.gap - 0.001);
                }
                let thumb = Rect::from_min_size(card.min, card.size() - sizing.trim);
                let fitted = aspect_fit_rect(vec2(ratio, 1.0), thumb);
                assert!(thumb.expand(0.001).contains_rect(fitted));
                assert!((fitted.width() - fitted.height() * ratio).abs() < 0.02);
                previous = card;
            }
        }
    }
}

#[test]
fn keyboard_follows_the_item_center_across_rows_and_pages() {
    // One wide and one square, then three squares, then one wide item.
    let gallery = layout(320.0, &[2.0, 1.0, 1.0, 1.0, 1.0, 2.0]);
    let go = |index, key| gallery.destination(Some(index), key, 252.0).unwrap();
    assert_eq!(go(1, Key::ArrowDown), 4);
    assert_eq!(go(3, Key::ArrowUp), 0);
    assert_eq!(go(1, Key::ArrowRight), 2);
    assert_eq!(go(2, Key::ArrowLeft), 1);
    assert_eq!(go(1, Key::PageDown), 5);
    assert_eq!(go(5, Key::PageUp), 0);
    assert_eq!(go(5, Key::ArrowDown), 5);
    assert_eq!(go(5, Key::ArrowRight), 5);
    assert_eq!(go(1, Key::ArrowUp), 1);
    assert_eq!(gallery.destination(None, Key::ArrowDown, 500.0), Some(0));
    assert_eq!(
        layout(320.0, &[]).destination(None, Key::ArrowDown, 500.0),
        None
    );
}

#[test]
fn grouped_selection_and_keys_skip_headers_and_collapsed_items() {
    let section = |name, indices: [usize; 2]| GroupSection {
        key: GroupKey::Name(name),
        item_indices: indices.into(),
    };
    let groups = GroupProjection {
        sections: vec![
            section(NameGroup::QToZ, [2, 5]),
            section(NameGroup::IToP, [0, 3]),
            section(NameGroup::AToH, [1, 4]),
        ],
    };
    let collapsed = [GroupKey::Name(NameGroup::IToP)].into_iter().collect();
    let mut gallery = Gallery::project(6, &groups, &collapsed);
    gallery.arrange(sizing(360.0), &[1.0, 1.0, 2.0, 1.0, 2.0, 1.0]);
    assert_eq!(&*gallery.grouped_order().unwrap().0, &[2, 5, 1, 4]);
    assert!(gallery.item_rect(0).is_none());
    assert_eq!(gallery.destination(Some(5), Key::ArrowDown, 500.0), Some(4));
    assert_eq!(gallery.destination(Some(1), Key::ArrowLeft, 500.0), Some(5));
    let first = gallery.item_rect(2).unwrap();
    let last = gallery.item_rect(4).unwrap();
    let headers = Rect::from_min_max(pos2(0.0, first.bottom()), pos2(gallery.width, last.top()));
    assert!(gallery.hits(headers).is_empty());
    assert!(gallery.visible(headers.top(), headers.bottom()).is_empty());
    let mut frame = RectangleSelectionFrame::default();
    let view = Rect::from_min_size(pos2(80.0, 65.0), vec2(360.0, 160.0));
    let metrics = RectangleSelectionMetrics::Gallery(Arc::new(gallery));
    frame.begin(
        view,
        0.0,
        last.top(),
        0.0,
        last.top(),
        Some(metrics.clone()),
    );
    let point = frame
        .screen_to_content(view.min + vec2(last.center().x, 5.0))
        .unwrap();
    let selection = Rect::from_center_size(point, Vec2::splat(4.0));
    assert_eq!(
        collect_indices_in_rect(selection, metrics),
        [4].into_iter().collect()
    );
}

#[test]
fn large_listing_only_visits_rows_overlapping_the_viewport() {
    let gallery = layout(320.0, &vec![1.0; 100_000]);
    let row = gallery.item_rect(60_000).unwrap();
    assert_eq!(gallery.visible(row.top(), row.bottom()), 60_000..60_003);
    let next = gallery.item_rect(60_003).unwrap();
    assert!(gallery.visible(row.bottom(), next.top()).is_empty());
    assert_eq!(gallery.hits(row), [60_000].into_iter().collect());
    let end = gallery.item_rect(99_999).unwrap();
    assert_eq!(gallery.visible(end.top(), gallery.height), 99_999..100_000);
    assert_eq!(end.size(), vec2(104.0, 124.0));
}

#[test]
fn incremental_reflow_matches_a_fresh_layout_after_out_of_order_updates() {
    let groups = GroupProjection {
        sections: [NameGroup::AToH, NameGroup::IToP, NameGroup::QToZ]
            .into_iter()
            .enumerate()
            .map(|(i, group)| GroupSection {
                key: GroupKey::Name(group),
                item_indices: (i..120).step_by(3).collect(),
            })
            .collect(),
    };
    for projection in [&GroupProjection::default(), &groups] {
        let mut ratios = vec![1.0; 120];
        let mut incremental = Gallery::project(120, projection, &Default::default());
        let sizing = sizing(735.5);
        incremental.arrange(sizing, &ratios);
        for (first, count) in [(48, 1), (4, 9), (119, 1), (22, 1), (38, 8), (0, 1), (82, 7)] {
            for pos in first..first + count {
                ratios[incremental.index(pos)] = [0.4, 1.5, 2.2, 0.6][pos % 4];
            }
            incremental.reflow(sizing, &ratios, first..first + count, 0..0);
            let mut fresh = Gallery::project(120, projection, &Default::default());
            fresh.arrange(sizing, &ratios);
            assert!((incremental.height - fresh.height).abs() < 0.01);
            for (a, b) in incremental.rects.iter().zip(fresh.rects) {
                assert!(a.min.distance(b.min) < 0.01 && a.max.distance(b.max) < 0.01);
            }
        }
    }
}
