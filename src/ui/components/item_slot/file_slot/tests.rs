use super::*;
use crate::ui::cache::CacheManager;
use crate::ui::icon_loader::IconFailureTracker;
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
    let ctx = egui::Context::default();
    let item = FileEntry::from_path("image.jpg".into(), false);
    let image = egui::ColorImage::filled([2, 1], egui::Color32::WHITE);
    let thumb = ctx.load_texture("thumbnail", image.clone(), Default::default());
    let icon = ctx.load_texture("icon", image, Default::default());
    let mut icons = IconLoader::new();
    icons.extension_cache.put("jpg_Jumbo".into(), icon.clone());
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
            thumbnail_size: 128.0,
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
        let output = ctx.run_ui(Default::default(), |ui| {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(160.));
            if !visible {
                ui.set_clip_rect(rect.translate(egui::vec2(0., 200.)));
            }
            render_file_slot(ui, rect, &mut slot, &mut requests);
            next = ui.next_auto_id();
        });
        assert_eq!(slot.drawn.shows_thumbnail, bucket.is_some());
        assert_eq!(
            slot.drawn.icon.is_some(),
            !scrolling || tooltip || (visible && bucket.is_none())
        );
        assert!(slot.rename_name_rect.is_some());
        if visible {
            let id = if bucket.is_some() {
                thumb.id()
            } else {
                icon.id()
            };
            assert!(output
                .shapes
                .iter()
                .any(|entry| entry.shape.texture_id() == id));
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
