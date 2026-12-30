use super::*;
use crate::domain::grid_preferences::{GridPreferences, ThumbnailLayout};
use crate::domain::icon_area::{IconArea, IconAreas};
use crate::domain::icon_pack::{IconPack, IconStyle};
use crate::ui::cache::CacheManager;
use crate::ui::icon_loader::IconFailureTracker;
use crate::ui::icon_pack::{self, IconId};
use std::path::PathBuf;

#[derive(Default)]
struct Requests(Vec<u32>);

impl ItemSlotOperations for Requests {
    fn request_thumbnail_load(&mut self, _: PathBuf, size: u32, _: Option<usize>, _: u64) {
        self.0.push(size);
    }
    fn request_icon_load(&mut self, _: PathBuf) {
        panic!("the type icon is cached");
    }
    fn request_folder_scan(&mut self, _: PathBuf) {
        unreachable!();
    }
    fn request_folder_preview_load(&mut self, _: PathBuf, _: u32) {
        unreachable!();
    }
    fn rename_item(&mut self, _: usize) {
        unreachable!();
    }
}

#[test]
fn scrolling_reuses_the_thumbnail_and_keeps_fallbacks_and_upgrades() {
    check_scrolling(GridPreferences::default(), None);
}

#[test]
fn compact_shows_the_full_portrait_with_its_badge_and_size() {
    let grid = GridPreferences {
        media_badge: MediaBadge::Extension,
        layout: ThumbnailLayout::Compact,
        show_file_sizes: true,
        ..Default::default()
    };
    check_scrolling(grid, None);
}

#[test]
fn gallery_shows_the_full_landscape_with_its_badge_and_size() {
    for media_badge in [MediaBadge::Icon, MediaBadge::Extension] {
        check_scrolling(
            GridPreferences {
                layout: ThumbnailLayout::Gallery,
                media_badge,
                show_file_sizes: true,
                ..Default::default()
            },
            None,
        );
    }
}

#[test]
fn square_crops_the_cached_thumbnail_and_keeps_badges_and_sizes() {
    for media_badge in [MediaBadge::Icon, MediaBadge::Extension] {
        check_scrolling(
            GridPreferences {
                layout: ThumbnailLayout::Square,
                media_badge,
                show_file_sizes: true,
                ..Default::default()
            },
            None,
        );
    }
}

#[test]
fn type_badge_follows_file_icons_even_when_scrolling_or_using_custom_symbols() {
    let grid = GridPreferences {
        media_badge: MediaBadge::Icon,
        ..Default::default()
    };
    for area in [None, Some(IconArea::Symbols), Some(IconArea::Files)] {
        check_scrolling(grid, area);
    }
}

fn check_scrolling(grid: GridPreferences, custom_area: Option<IconArea>) {
    let ctx = egui::Context::default();
    let item = FileEntry::from_path("clip.mp4".into(), false);
    let dimensions = if grid.layout == ThumbnailLayout::Compact {
        [9, 16]
    } else {
        [2, 1]
    };
    let image = egui::ColorImage::filled(dimensions, egui::Color32::WHITE);
    let thumb = ctx.load_texture("thumbnail", image, Default::default());
    let shell_icon = ctx.load_texture(
        "shell_icon",
        egui::ColorImage::filled([32, 32], egui::Color32::YELLOW),
        Default::default(),
    );
    let mut icons = IconLoader::new();
    icons
        .extension_cache
        .put("mp4_Jumbo".into(), shell_icon.clone());
    if let Some(area) = custom_area {
        let mut areas = IconAreas::NONE;
        areas.set(area, true);
        let style = IconStyle {
            pack: IconPack::Lucide,
            ..Default::default()
        };
        icon_pack::remember(&ctx, style, areas);
    }
    let icon = if custom_area == Some(IconArea::Files) {
        icon_pack::id_texture(&ctx, IconArea::Files, IconId::FileVideo, IconSize::Jumbo).unwrap()
    } else {
        shell_icon
    };
    let mut layout = None;
    let _ = ctx.run_ui(Default::default(), |ui| {
        layout = Some(layout::GridLayout::new(ui, 128.0, grid, false));
    });
    let layout = layout.unwrap();
    let mut draw = |bucket: Option<u32>, scrolling: bool, tooltip, visible: bool| {
        let mut cache = CacheManager::new();
        if let Some(bucket) = bucket {
            cache.texture_cache.put(item.path.clone(), thumb.clone());
            cache.note_attempted_thumbnail_bucket(&item.path, bucket);
        }
        let mut requests = Requests::default();
        let mut slot = ItemSlotContext {
            item: &item,
            idx: 0,
            layout,
            size_label: grid.show_file_sizes.then_some("4 KB"),
            hover_scale: 1.0,
            is_renaming: false,
            renaming_text: None,
            focus_rename: false,
            rename_name_rect: None,
            is_recycle_bin_view: false,
            is_computer_view: false,
            texture_cache: &mut cache.texture_cache,
            attempted_thumbnail_bucket: &cache.attempted_thumbnail_bucket,
            icon_loader: &mut icons,
            scanned_folders: &mut lru::LruCache::unbounded(),
            loading_set: &mut cache.loading_set,
            loading_icons: &mut Default::default(),
            failed_icons: &IconFailureTracker::new(8.try_into().unwrap()),
            folder_preview_cache: &mut cache.folder_preview_cache,
            folder_preview_loading: &mut cache.folder_preview_loading,
            skip_folder_media_reads: false,
            failed_thumbnails: &cache.failed_thumbnails,
            pending_upload_set: &mut cache.pending_upload_set,
            is_dense_mode: false,
            is_scrolling: scrolling,
            icon_for_tooltip: tooltip,
            low_res_thumbnails_while_scrolling: false,
            low_res_folder_previews_while_scrolling: false,
            allow_thumbnail_requests: visible,
            thumbnail_requests_this_frame: &mut 0,
            folder_preview_requests_this_frame: &mut 0,
            item_tag_ids: None,
            tag_definitions: &Default::default(),
            drawn: Default::default(),
        };
        let mut next = egui::Id::NULL;
        let card_size = if layout.is_gallery() {
            egui::vec2(244.0, 122.0) + layout.gallery_trim()
        } else {
            layout.item_size
        };
        let card = egui::Rect::from_min_size(egui::pos2(16.0, 16.0), card_size);
        let output = ctx.run_ui(Default::default(), |ui| {
            if !visible {
                ui.set_clip_rect(card.translate(egui::vec2(0., 200.)));
            }
            render_item_slot(ui, layout.content_rect(card), &mut slot, &mut requests);
            next = ui.next_auto_id();
        });
        assert_eq!(slot.drawn.shows_thumbnail, bucket.is_some());
        let show_icon = visible && (bucket.is_none() || grid.media_badge == MediaBadge::Icon);
        assert_eq!(
            slot.drawn.icon.is_some(),
            !scrolling || tooltip || show_icon
        );
        assert!(slot.rename_name_rect.is_some());
        let text_bounds = |label: &str| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.galley.rect.translate(text.pos.to_vec2()))
                }
                _ => None,
            })
        };
        assert_eq!(
            text_bounds("MP4").is_some(),
            visible && bucket.is_some() && grid.media_badge == MediaBadge::Extension
        );
        assert_eq!(
            text_bounds("4 KB").is_some(),
            visible && grid.show_file_sizes
        );
        if let Some(size) = text_bounds("4 KB") {
            let name = text_bounds(&item.name).unwrap();
            assert!(name.bottom() <= size.top());
            assert!((name.center().x - size.center().x).abs() <= 1.0);
            assert!(card.contains_rect(size));
        }
        let texture_bounds = |id| {
            // egui can retain clipped thumbnail meshes until tessellation.
            output
                .shapes
                .iter()
                .find(|entry| entry.shape.texture_id() == id)
                .map(|entry| {
                    entry
                        .shape
                        .visual_bounding_rect()
                        .intersect(entry.clip_rect)
                })
                .filter(egui::Rect::is_positive)
        };
        assert_eq!(
            texture_bounds(thumb.id()).is_some(),
            visible && bucket.is_some()
        );
        if let Some(image) = texture_bounds(thumb.id()) {
            let mesh = output
                .shapes
                .iter()
                .find_map(|entry| match &entry.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == thumb.id() => Some(mesh),
                    _ => None,
                })
                .unwrap();
            let mut uv = egui::Rect::NOTHING;
            for vertex in &mesh.vertices {
                uv.extend_with(vertex.uv);
            }
            if grid.layout == ThumbnailLayout::Square {
                assert_eq!(image.size(), egui::Vec2::splat(122.0));
                assert_eq!(uv.min, egui::pos2(0.25, 0.0));
                assert_eq!(uv.max, egui::pos2(0.75, 1.0));
            } else {
                assert_eq!(uv.size(), egui::Vec2::splat(1.0));
                let ratio = dimensions[0] as f32 / dimensions[1] as f32;
                assert!((image.width() / image.height() - ratio).abs() < 0.001);
                if grid.layout == ThumbnailLayout::Compact {
                    let (bounds, _) = layout.file(layout.content_rect(card));
                    assert!((image.height() - bounds.height()).abs() < 0.001);
                    assert!(image.center().distance(bounds.center()) < 0.001);
                }
                if layout.is_gallery() {
                    assert_eq!(image.size(), egui::vec2(244.0, 122.0));
                }
            }
            assert!(image.bottom() <= text_bounds(&item.name).unwrap().top());
        }
        let icon_rect = texture_bounds(icon.id());
        assert_eq!(icon_rect.is_some(), show_icon);
        if show_icon && bucket.is_some() {
            let rect = icon_rect.unwrap();
            assert_eq!(rect.size(), egui::Vec2::splat(18.0));
            assert!(texture_bounds(thumb.id()).unwrap().contains_rect(rect));
        }
        (next, requests.0)
    };
    let (next, requests) = draw(Some(512), true, false, true);
    assert!(requests.is_empty());
    assert_eq!(draw(Some(512), false, false, true), (next, vec![]));
    assert_eq!(draw(Some(512), true, true, true), (next, vec![]));
    assert_eq!(draw(Some(128), true, false, false), (next, vec![]));
    assert_eq!(draw(None, true, false, false), (next, vec![]));
    assert_eq!(draw(Some(128), true, false, true), (next, vec![257]));
    assert_eq!(draw(None, true, false, true), (next, vec![257]));
}
