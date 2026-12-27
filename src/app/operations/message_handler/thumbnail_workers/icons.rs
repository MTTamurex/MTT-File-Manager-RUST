//! Share one borrowed panel index and one validation path for icon results.
use super::super::inactive_paths::InactivePaths;
use super::ImageViewerApp;
use crate::app::init_workers::IconResponse;
use crate::app::operations::thumbnails::icons::{
    icon_size_suffix, remove_loading_extension, shared_extension_key,
};
use crate::domain::thumbnail::{is_valid_rgba_buffer, MAX_ICON_SIDE};
use crate::ui::icon_loader::{IconFailureTracker, IconLoadTracker, IconLoader};
use eframe::egui;
use lru::LruCache;
use rustc_hash::FxHashMap;
use std::time::{Duration, Instant};

const PREWARM: usize = usize::MAX;
const MAX_PREWARM_UPLOADS_PER_FRAME: usize = 16;

impl ImageViewerApp {
    pub(in crate::app::operations::message_handler) fn process_icon_worker_results(
        &mut self,
        ctx: &egui::Context,
    ) {
        let (max_uploads, max_messages) = if self.is_video_playing_docked() {
            (8, 48)
        } else {
            (64, 256)
        };
        let budget = if self.frame_time_peak_ms > 33.33 {
            Duration::from_millis(3)
        } else if self.frame_time_peak_ms > 25.0 {
            Duration::from_millis(4)
        } else {
            Duration::from_millis(6)
        };
        let mut icons = IconResults {
            generation: self.generation,
            inactive: InactivePaths::new(
                self.dual_panel_enabled,
                self.dual_panel_inactive_state.as_ref(),
            ),
            loader: &mut self.item_icon_loader,
            loading: &mut self.loading_icons,
            loading_extensions: &mut self.loading_extensions,
            failed: &mut self.failed_icons,
            failed_extensions: &mut self.failed_extensions,
        };
        let mut prewarmed = 0;
        let mut regular = 0;
        let start = Instant::now();
        for _ in 0..max_messages {
            if regular >= max_uploads
                || prewarmed >= MAX_PREWARM_UPLOADS_PER_FRAME
                || start.elapsed() >= budget
            {
                break;
            }
            let Ok(result) = self.icon_res_receiver.try_recv() else {
                return;
            };
            // Rejected or already cached results use the message budget only.
            let prewarm = result.1 == PREWARM;
            if !icons.apply(ctx, result) {
                continue;
            }
            if prewarm {
                prewarmed += 1;
            } else {
                regular += 1;
            }
        }
        ctx.request_repaint();
    }
}

struct IconResults<'a> {
    generation: usize,
    inactive: InactivePaths<'a>,
    loader: &'a mut IconLoader,
    loading: &'a mut IconLoadTracker,
    loading_extensions: &'a mut FxHashMap<String, u64>,
    failed: &'a mut IconFailureTracker,
    failed_extensions: &'a mut LruCache<String, Instant>,
}

impl IconResults<'_> {
    /// Returns whether new pixels were uploaded.
    fn apply(&mut self, ctx: &egui::Context, result: IconResponse) -> bool {
        let (path, generation, size, request_id, pixels, width, height) = result;
        let shared = shared_extension_key(&path, size);
        // Even an empty or retired result must release its own loading marker.
        if let Some(key) = &shared {
            remove_loading_extension(self.loading_extensions, key, request_id);
        }
        let prewarm = generation == PREWARM;
        if !prewarm && !self.loading.remove(&path, size, request_id) {
            return false;
        }
        let current = generation == self.generation || self.inactive.is_current(generation);
        if !is_valid_rgba_buffer(width, height, MAX_ICON_SIDE, pixels.len()) {
            // Workers also send empty responses for retired generations.
            // Only a failure from a current pane should suppress retries.
            if !prewarm && current {
                if let Some(key) = shared {
                    self.failed_extensions.put(key, Instant::now());
                } else {
                    self.failed.insert(path, size);
                }
            }
            return false;
        }
        let upload = |key: &str| {
            ctx.load_texture(
                key,
                egui::ColorImage::from_rgba_unmultiplied(
                    [width as usize, height as usize],
                    &pixels,
                ),
                egui::TextureOptions::LINEAR,
            )
        };
        if prewarm {
            // Synthetic paths only seed the extension cache.
            let Some(key) = shared else { return false };
            if self.loader.extension_cache.contains(&key) {
                return false;
            }
            let texture = upload(&key);
            self.loader.extension_cache.put(key, texture);
            return true;
        }
        // Both panes own live requests, including Miller ancestor columns
        // outside the focused listing. Only late results need a path lookup.
        if !current && !self.inactive.contains(&path) {
            return false;
        }
        if let Some(key) = &shared {
            self.failed_extensions.pop(key);
        }
        let cache_key = format!("{}_{}", path.to_string_lossy(), icon_size_suffix(size));
        if self.loader.icon_cache.contains(&cache_key) {
            return false;
        }
        if let Some(key) = shared {
            if let Some(texture) = self.loader.extension_cache.get(&key) {
                self.loader.icon_cache.put(cache_key, texture.clone());
                return false;
            }
            let texture = upload(&cache_key);
            self.loader.extension_cache.put(key, texture.clone());
            self.loader.icon_cache.put(cache_key, texture);
        } else {
            let texture = upload(&cache_key);
            self.loader.icon_cache.put(cache_key, texture);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::file_entry::IconSize;
    use std::num::NonZeroUsize;

    #[test]
    fn inactive_miller_ancestor_icons_require_a_live_request_and_pane() {
        let ctx = egui::Context::default();
        let cap = NonZeroUsize::new(8).unwrap();
        let mut panel = crate::tabs::test_panel_snapshot("parent/child");
        panel.view_mode = crate::domain::file_entry::ViewMode::Miller;
        panel.generation = 7;
        // Only the focused column is in panel.items. The ancestor column
        // submits its own requests through the same panel generation.
        let mut icons = IconResults {
            generation: 2,
            inactive: InactivePaths::new(true, Some(&panel)),
            loader: &mut IconLoader::new(),
            loading: &mut IconLoadTracker::default(),
            loading_extensions: &mut FxHashMap::default(),
            failed: &mut IconFailureTracker::new(cap),
            failed_extensions: &mut LruCache::new(cap),
        };
        let path = std::path::PathBuf::from("parent/file.ico");
        let size = IconSize::Large;
        let result = |generation, id| (path.clone(), generation, size, id, vec![0; 4].into(), 1, 1);
        icons.loading.insert(path.clone(), size, 1);
        assert!(!icons.apply(&ctx, result(5, 1)));
        assert!(!icons.loader.has_cached_file_icon(&path));
        icons.loading.insert(path.clone(), size, 3);
        assert!(!icons.apply(&ctx, result(7, 2)));
        assert!(icons.loading.contains(&path, size));
        assert!(icons.apply(&ctx, result(7, 3)));
        assert!(icons.loader.has_cached_file_icon(&path));
        assert!(!icons.loading.contains(&path, size));
    }

    #[test]
    fn inactive_failures_are_remembered_only_for_the_current_request() {
        let ctx = egui::Context::default();
        let cap = NonZeroUsize::new(8).unwrap();
        let mut panel = crate::tabs::test_panel_snapshot("C:\\");
        panel.generation = 7;
        let paths = ["file.sys", "file.ico"].map(std::path::PathBuf::from);
        panel.items = std::sync::Arc::new(
            paths
                .iter()
                .map(|path| crate::domain::file_entry::FileEntry::from_path(path.clone(), false))
                .collect(),
        );
        panel.visible_index_range = Some((0, 1));
        let mut icons = IconResults {
            generation: 2,
            inactive: InactivePaths::new(true, Some(&panel)),
            loader: &mut IconLoader::new(),
            loading: &mut IconLoadTracker::default(),
            loading_extensions: &mut FxHashMap::default(),
            failed: &mut IconFailureTracker::new(cap),
            failed_extensions: &mut LruCache::new(cap),
        };
        for generation in [5, 7] {
            for path in &paths {
                let size = IconSize::Large;
                icons.loading.insert(path.clone(), size, 3);
                assert!(!icons.apply(
                    &ctx,
                    (path.clone(), generation, size, 3, Vec::new().into(), 0, 0)
                ));
                assert!(!icons.loading.contains(path, size));
            }
            assert_eq!(
                icons.failed_extensions.contains("dll_Large"),
                generation == 7
            );
            assert_eq!(
                icons.failed.contains(&paths[1], IconSize::Large),
                generation == 7
            );
        }
    }

    #[test]
    fn prewarm_validates_pixels_releases_its_marker_and_only_uploads_once() {
        let ctx = egui::Context::default();
        let cap = NonZeroUsize::new(8).unwrap();
        let mut icons = IconResults {
            generation: 2,
            inactive: InactivePaths::default(),
            loader: &mut IconLoader::new(),
            loading: &mut IconLoadTracker::default(),
            loading_extensions: &mut FxHashMap::default(),
            failed: &mut IconFailureTracker::new(cap),
            failed_extensions: &mut LruCache::new(cap),
        };
        let result = |generation, id, len| {
            (
                "file.sys".into(),
                generation,
                IconSize::Large,
                id,
                vec![0; len].into(),
                1,
                1,
            )
        };
        let key = "dll_Large";
        icons.loading_extensions.insert(key.into(), 2);
        assert!(!icons.apply(&ctx, result(PREWARM, 1, 3)));
        assert!(icons.loading_extensions.contains_key(key));
        assert!(!icons.apply(&ctx, result(PREWARM, 2, 3)));
        assert!(icons.loading_extensions.is_empty());
        assert!(icons.failed_extensions.is_empty());
        assert!(icons.apply(&ctx, result(PREWARM, 3, 4)));
        assert!(!icons.apply(&ctx, result(PREWARM, 4, 4)));
        assert!(icons.loader.icon_cache.is_empty());
        assert!(icons.loader.extension_cache.contains(key));

        icons.loading.insert("file.sys".into(), IconSize::Large, 5);
        assert!(!icons.apply(&ctx, result(1, 5, 4)));
        assert!(icons.loading.is_empty());
        assert!(icons.loader.icon_cache.is_empty());
        icons.loading.insert("file.sys".into(), IconSize::Large, 6);
        assert!(!icons.apply(&ctx, result(2, 6, 4)));
        assert_eq!(
            icons.loader.icon_cache.peek("file.sys_Large").unwrap().id(),
            icons.loader.extension_cache.peek(key).unwrap().id()
        );
        let mut archive: IconResponse = result(2, 7, 4);
        archive.0 = "archive.zip/file.sys".into();
        icons.loading.insert(archive.0.clone(), IconSize::Large, 7);
        assert!(icons.apply(&ctx, archive));
        assert_ne!(
            icons
                .loader
                .icon_cache
                .peek("archive.zip/file.sys_Large")
                .unwrap()
                .id(),
            icons.loader.extension_cache.peek(key).unwrap().id()
        );
    }
}
