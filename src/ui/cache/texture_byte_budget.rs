//! Byte budgets for the GPU texture caches.
//!
//! The thumbnail and folder-preview caches are sized by item count, which
//! says nothing about GPU memory: a 512 px thumbnail costs ~1 MiB, a 128 px one
//! 64 KiB. On D3D12 every texture heap block the allocator creates is charged
//! to process commit (Private Bytes), and a block is only returned once every
//! texture in it is gone, so the peak of live texture bytes sets how many
//! blocks the process keeps. Capping the bytes caps that peak.
//!
//! Visible entries are never evicted. The budget also never drops below twice
//! the visible bytes, so the rows the grid prefetches around the viewport stay
//! cached instead of being evicted and re-requested in a loop.

use super::{CacheManager, FxHashSet};
use eframe::egui;
use lru::LruCache;
use std::path::PathBuf;

/// GPU bytes the file-thumbnail cache may hold.
const THUMBNAIL_TEXTURE_BUDGET_BYTES: usize = 48 * 1024 * 1024;
/// GPU bytes the composed folder-preview cache may hold.
const FOLDER_PREVIEW_TEXTURE_BUDGET_BYTES: usize = 32 * 1024 * 1024;
/// The budget never drops below this multiple of the visible bytes.
const VISIBLE_BYTES_HEADROOM: usize = 2;

fn texture_bytes(texture: &egui::TextureHandle) -> usize {
    let [width, height] = texture.size();
    width.saturating_mul(height).saturating_mul(4)
}

/// Evicts least-recently-used entries outside `protected` until the cache
/// fits its budget. Returns the evicted paths.
fn enforce_budget<T: std::borrow::Borrow<egui::TextureHandle>>(
    cache: &mut LruCache<PathBuf, T>,
    budget_bytes: usize,
    protected: Option<&FxHashSet<PathBuf>>,
) -> Vec<PathBuf> {
    let is_protected = |path: &PathBuf| protected.is_some_and(|paths| paths.contains(path));
    let mut total_bytes = 0usize;
    let mut protected_bytes = 0usize;
    for (path, texture) in cache.iter() {
        let bytes = texture_bytes(texture.borrow());
        total_bytes = total_bytes.saturating_add(bytes);
        if is_protected(path) {
            protected_bytes = protected_bytes.saturating_add(bytes);
        }
    }
    let limit = budget_bytes.max(protected_bytes.saturating_mul(VISIBLE_BYTES_HEADROOM));

    let mut evicted = Vec::new();
    let mut skipped = Vec::new();
    while total_bytes > limit {
        let Some((path, texture)) = cache.pop_lru() else {
            break;
        };
        if is_protected(&path) {
            skipped.push((path, texture));
            continue;
        }
        total_bytes = total_bytes.saturating_sub(texture_bytes(texture.borrow()));
        evicted.push(path);
    }
    // Reinsert oldest first so the protected entries keep their relative order.
    for (path, texture) in skipped {
        cache.put(path, texture);
    }
    evicted
}

impl CacheManager {
    /// Applies the thumbnail and folder-preview texture byte budgets.
    pub fn enforce_texture_byte_budgets(&mut self, visible_paths: Option<&FxHashSet<PathBuf>>) {
        let thumbnails = enforce_budget(
            &mut self.texture_cache,
            THUMBNAIL_TEXTURE_BUDGET_BYTES,
            visible_paths,
        );
        // Same bookkeeping as LRU eviction in `put_thumbnail`; the request
        // cooldown and attempted bucket are kept on purpose.
        for path in &thumbnails {
            self.pending_upload_set.remove(path);
        }
        enforce_budget(
            &mut self.folder_preview_cache,
            FOLDER_PREVIEW_TEXTURE_BUDGET_BYTES,
            visible_paths,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDE: usize = 512;
    const TEXTURE_BYTES: usize = SIDE * SIDE * 4;

    fn texture(ctx: &egui::Context, name: &str) -> egui::TextureHandle {
        ctx.load_texture(
            name,
            egui::ColorImage::filled([SIDE, SIDE], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        )
    }

    fn filled_cache(ctx: &egui::Context, count: usize) -> LruCache<PathBuf, egui::TextureHandle> {
        let mut cache = LruCache::new(std::num::NonZeroUsize::new(count.max(1)).unwrap());
        for index in 0..count {
            let name = format!("item{index}");
            cache.put(PathBuf::from(&name), texture(ctx, &name));
        }
        cache
    }

    #[test]
    fn evicts_oldest_entries_until_within_budget() {
        let ctx = egui::Context::default();
        let mut cache = filled_cache(&ctx, 10);

        let evicted = enforce_budget(&mut cache, 4 * TEXTURE_BYTES, None);

        assert_eq!(evicted.len(), 6);
        assert_eq!(evicted[0], PathBuf::from("item0"));
        assert_eq!(cache.len(), 4);
        assert!(cache.contains(&PathBuf::from("item9")));
    }

    #[test]
    fn keeps_visible_entries_even_when_they_are_oldest() {
        let ctx = egui::Context::default();
        let mut cache = filled_cache(&ctx, 10);
        let visible: FxHashSet<PathBuf> = [PathBuf::from("item0")].into_iter().collect();

        let evicted = enforce_budget(&mut cache, 2 * TEXTURE_BYTES, Some(&visible));

        assert!(cache.contains(&PathBuf::from("item0")));
        assert!(!evicted.contains(&PathBuf::from("item0")));
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn budget_never_drops_below_twice_the_visible_bytes() {
        let ctx = egui::Context::default();
        let mut cache = filled_cache(&ctx, 10);
        let visible: FxHashSet<PathBuf> = (6..10)
            .map(|index| PathBuf::from(format!("item{index}")))
            .collect();

        let evicted = enforce_budget(&mut cache, TEXTURE_BYTES, Some(&visible));

        // Four visible textures raise the limit to eight textures.
        assert_eq!(evicted.len(), 2);
        assert_eq!(cache.len(), 8);
        assert!(visible.iter().all(|path| cache.contains(path)));
    }

    #[test]
    fn within_budget_evicts_nothing() {
        let ctx = egui::Context::default();
        let mut cache = filled_cache(&ctx, 3);

        assert!(enforce_budget(&mut cache, 3 * TEXTURE_BYTES, None).is_empty());
        assert_eq!(cache.len(), 3);
    }
}
