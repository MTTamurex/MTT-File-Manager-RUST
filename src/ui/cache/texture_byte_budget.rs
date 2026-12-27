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
use std::path::{Path, PathBuf};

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

/// Immediately after `promote_visible`, the first protected LRU marks the
/// start of the visible entries. A grid estimate can omit the detail panel.
pub(super) fn trim_promoted<T>(
    cache: &mut LruCache<PathBuf, T>,
    target: usize,
    visible: Option<&FxHashSet<PathBuf>>,
) -> usize {
    let before = cache.len();
    while cache.len() > target {
        if visible.is_some_and(|paths| {
            cache.len() <= paths.len() && cache.peek_lru().is_some_and(|(p, _)| paths.contains(p))
        }) {
            break;
        }
        cache.pop_lru();
    }
    before - cache.len()
}

/// Before allocating a GPU texture, make the oldest offscreen entry the
/// eviction candidate. If the entire cache is visible, skip offscreen work.
pub(crate) fn prepare_texture_slot<T>(
    cache: &mut LruCache<PathBuf, T>,
    path: &Path,
    visible: Option<&FxHashSet<PathBuf>>,
) -> bool {
    let Some(visible) = visible else { return true };
    if cache.len() < cache.cap().get()
        || cache
            .peek_lru()
            .is_some_and(|(old, _)| !visible.contains(old))
        || cache.contains(path)
    {
        return true;
    }

    // The frame already promoted visible entries. Only scan on a collision.
    let candidate = cache
        .iter()
        .rev()
        .find(|(key, _)| !visible.contains(*key))
        .map(|(key, _)| key.clone());
    if let Some(candidate) = candidate {
        cache.demote(&candidate);
        return true;
    }
    visible.contains(path)
}

/// Evicts least-recently-used entries outside `protected` until the cache
/// fits its budget. Eviction does not change the queue of pending uploads.
fn enforce_budget<T: std::borrow::Borrow<egui::TextureHandle>>(
    cache: &mut LruCache<PathBuf, T>,
    budget_bytes: usize,
    protected: Option<&FxHashSet<PathBuf>>,
) {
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
    }
    // Reinsert oldest first so the protected entries keep their relative order.
    for (path, texture) in skipped {
        cache.put(path, texture);
    }
}

impl CacheManager {
    /// Applies the thumbnail and folder-preview texture byte budgets.
    pub fn enforce_texture_byte_budgets(&mut self, visible_paths: Option<&FxHashSet<PathBuf>>) {
        enforce_budget(
            &mut self.texture_cache,
            THUMBNAIL_TEXTURE_BUDGET_BYTES,
            visible_paths,
        );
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

        enforce_budget(&mut cache, 4 * TEXTURE_BYTES, None);
        assert!(!cache.contains(&PathBuf::from("item0")));
        assert_eq!(cache.len(), 4);
        assert!(cache.contains(&PathBuf::from("item9")));
    }

    #[test]
    fn keeps_visible_entries_even_when_they_are_oldest() {
        let ctx = egui::Context::default();
        let mut cache = filled_cache(&ctx, 10);
        let visible: FxHashSet<PathBuf> = [PathBuf::from("item0")].into_iter().collect();

        enforce_budget(&mut cache, 2 * TEXTURE_BYTES, Some(&visible));
        assert!(cache.contains(&PathBuf::from("item0")));
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn budget_never_drops_below_twice_the_visible_bytes() {
        let ctx = egui::Context::default();
        let mut cache = filled_cache(&ctx, 10);
        let visible: FxHashSet<PathBuf> = (6..10)
            .map(|index| PathBuf::from(format!("item{index}")))
            .collect();

        enforce_budget(&mut cache, TEXTURE_BYTES, Some(&visible));

        // Four visible textures raise the limit to eight textures.
        assert_eq!(cache.len(), 8);
        assert!(visible.iter().all(|path| cache.contains(path)));
    }

    #[test]
    fn within_budget_evicts_nothing() {
        let ctx = egui::Context::default();
        let mut cache = filled_cache(&ctx, 3);

        enforce_budget(&mut cache, 3 * TEXTURE_BYTES, None);
        assert_eq!(cache.len(), 3);
    }

    #[test]
    fn offscreen_uploads_cannot_displace_a_full_viewport() {
        let ctx = egui::Context::default();
        let mut cache = CacheManager::new();
        cache.texture_cache = filled_cache(&ctx, 2);
        let [first, second, other] = ["item0", "item1", "item2"].map(PathBuf::from);
        let mut visible = FxHashSet::from_iter([first.clone(), second.clone()]);
        let incoming = texture(&ctx, "incoming");
        cache.put_thumbnail_preserving_visible(other.clone(), incoming.clone(), &visible);
        assert!(visible.iter().all(|path| cache.has_thumbnail(path)));
        assert!(!cache.has_thumbnail(&other));
        assert_eq!(cache.thumbnail_trace.upload_evictions, 0);

        // A replacement uses the existing slot. When a different item scrolls
        // out, it becomes the eviction candidate even if it was just touched.
        cache.put_thumbnail_preserving_visible(second.clone(), incoming.clone(), &visible);
        assert_eq!(cache.get_thumbnail(&second).unwrap().id(), incoming.id());
        visible.remove(&second);
        cache.put_thumbnail_preserving_visible(other.clone(), incoming, &visible);
        assert!(cache.has_thumbnail(&first));
        assert!(cache.has_thumbnail(&other));
        assert!(!cache.has_thumbnail(&second));
        assert_eq!(cache.thumbnail_trace.upload_evictions, 1);
    }

    #[test]
    fn trimming_keeps_the_detail_preview_and_both_panels_visible() {
        let ctx = egui::Context::default();
        let mut cache = CacheManager::new();
        let handle = texture(&ctx, "visible");
        let [left, right, detail, offscreen] =
            ["left", "right", "detail", "other"].map(PathBuf::from);
        let visible = FxHashSet::from_iter([left.clone(), right.clone(), detail.clone()]);
        for path in [&left, &right, &detail, &offscreen] {
            cache.put_thumbnail(path.clone(), handle.clone());
            cache.put_folder_preview(path.clone(), handle.clone());
        }
        // The grid estimate excludes the extra image in the detail panel.
        assert_eq!(
            cache.trim_thumbnail_caches(2, 0, 2, Some(&visible)),
            (1, 0, 1)
        );
        for path in &visible {
            assert!(cache.has_thumbnail(path) && cache.has_folder_preview(path));
        }
        let folders = &mut cache.folder_preview_cache;
        folders.resize(3.try_into().unwrap());
        assert!(!prepare_texture_slot(folders, &offscreen, Some(&visible)));
        assert!(prepare_texture_slot(folders, &detail, Some(&visible)));
    }

    #[test]
    fn evicting_a_texture_keeps_its_queued_upgrade_pending() {
        let ctx = egui::Context::default();
        let old = PathBuf::from("old.png");
        let handle = texture(&ctx, "thumbnail");
        let new = PathBuf::from("new.png");
        let check = |count: usize, evict: &dyn Fn(&mut CacheManager)| {
            let mut cache = CacheManager::new();
            cache.texture_cache.resize(count.try_into().unwrap());
            cache.put_thumbnail(old.clone(), handle.clone());
            cache.start_pending_upload(old.clone());
            for i in 1..count {
                cache.put_thumbnail(format!("{i}.png").into(), handle.clone());
            }
            evict(&mut cache);
            assert!(!cache.has_thumbnail(&old));
            assert!(cache.is_pending_upload(&old));
        };
        check(1, &|cache| cache.put_thumbnail(new.clone(), handle.clone()));
        check(1, &|cache| {
            cache.put_thumbnail_preserving_visible(new.clone(), handle.clone(), &Default::default())
        });
        check(1, &|cache| {
            cache.trim_thumbnail_caches(0, 0, 0, None);
        });
        let over_budget = THUMBNAIL_TEXTURE_BUDGET_BYTES / TEXTURE_BYTES + 1;
        check(over_budget, &|cache| {
            cache.enforce_texture_byte_budgets(None);
        });
    }
}
