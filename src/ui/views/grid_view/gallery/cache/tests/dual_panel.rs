use super::*;
use crate::domain::file_entry::ViewMode;
use crate::domain::folder_lock::{FolderLock, FolderLockScope};
use crate::tabs::test_panel_snapshot;
use crate::ui::app::panels::dual_panel_viewports;
use egui::{pos2, Rect};

#[test]
fn switching_focus_keeps_each_gallery_at_its_own_scroll_position() {
    let left = Rect::from_min_size(pos2(0.0, 40.0), vec2(418.0, 340.0));
    let right = Rect::from_min_size(pos2(421.0, 40.0), vec2(530.5, 340.0));
    let (focused_left, idle_right) = dual_panel_viewports(left, right, 3.0);
    let (focused_right, idle_left) = dual_panel_viewports(right, left, 3.0);
    let ratios = [1.0, 16.0 / 9.0, 0.75, 1.5, 1.0].repeat(100);
    for (initial, switched, mut scroll) in [
        (focused_left, idle_left, 0.0),
        (focused_left, idle_left, 1517.0),
        (idle_right, focused_right, 4278.0),
    ] {
        let mut gallery = Gallery::project(ratios.len(), &Default::default(), &Default::default());
        let sizing = |viewport: Rect| Sizing {
            width: viewport.width(),
            ..SIZING
        };
        gallery.arrange(sizing(initial), &ratios);
        let mut frame = |viewport: Rect| {
            let height = viewport.height();
            if gallery.width != viewport.width() {
                let anchor = Anchor::capture(&gallery, scroll, height, None);
                gallery.arrange(sizing(viewport), &ratios);
                if let Some(anchor) = anchor {
                    scroll = anchor.scroll(&gallery, height);
                }
            }
            let visible = gallery.visible(scroll, scroll + height);
            let first =
                gallery.rects[visible.start].translate(viewport.min.to_vec2() - vec2(0.0, scroll));
            (scroll, visible, first)
        };
        let before = frame(initial);
        for _ in 0..8 {
            assert_eq!(frame(switched), before);
            assert_eq!(frame(initial), before);
        }
    }
}

#[test]
fn refocusing_a_locked_gallery_does_not_accumulate_scroll_from_measuring_the_same_rows() {
    let mut panel = test_panel_snapshot(r"C:\Folder");
    panel.view_mode = ViewMode::Grid;
    panel.current_folder_locked = true;
    let lock = FolderLock {
        view_mode: panel.view_mode,
        grid_layout: Some(crate::domain::grid_preferences::ThumbnailLayout::Gallery),
        sort_mode: panel.sort_mode,
        sort_descending: panel.sort_descending,
        folders_position: panel.folders_position,
        group_mode: panel.group_mode,
        group_descending: panel.group_descending,
        scope: FolderLockScope::CurrentFolder,
    };
    let locks = [(panel.path.clone(), lock)].into();
    let items = vec![FileEntry::from_path("image.jpg".into(), false); 300];
    let listing = Listing {
        generation: 1,
        count: items.len(),
        thumbnails: true,
        previews: true,
        folder_ratio: 1.0,
    };
    let mut cache = Cache::default();
    let collapsed = Default::default();
    let viewport = 300.0;
    let mut scroll = 1800.0;
    let mut positions = Vec::new();
    for _ in 0..8 {
        if panel.apply_folder_lock(&locks) {
            // Sorting publishes a new projection even for an ungrouped listing.
            panel.group_projection = Arc::default();
        }
        if cache.project(listing, &items, &panel.group_projection, &collapsed, None) {
            Arc::make_mut(&mut cache.gallery).arrange(SIZING, &cache.ratios);
        }
        let anchor = Anchor::capture(&cache.gallery, scroll, viewport, None).unwrap();
        if cache.refresh(SIZING, scroll, viewport, |_| Some(16.0 / 9.0)) {
            scroll = anchor.scroll(&cache.gallery, viewport);
        }
        positions.push((scroll, cache.gallery.visible(scroll, scroll + viewport)));
    }
    assert!(
        positions.windows(2).all(|pair| pair[0] == pair[1]),
        "{positions:?}"
    );
}
