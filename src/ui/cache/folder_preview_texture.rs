use super::CacheManager;
use crate::infrastructure::disk_cache::FolderPreviewSource;
use eframe::egui::TextureHandle;
use std::borrow::Borrow;
use std::path::{Path, PathBuf};

/// The texture often survives eviction of the much larger decoded RAM copy.
/// Keep the cover identity for exactly as long as the displayed pixels.
pub struct FolderPreviewTexture {
    pub(super) handle: TextureHandle,
    /// Whether the displayed pixels contain media, even during revalidation.
    pub(crate) has_media: bool,
    /// A confirmed empty folder differs from a texture kept during a refresh.
    source: TextureSource,
    pub(super) recheck: bool,
}

enum TextureSource {
    Snapshot(FolderPreviewSource),
    Resolved(Option<PathBuf>),
    Detached,
}

impl FolderPreviewTexture {
    pub(crate) fn needs_recheck(&self) -> bool {
        self.recheck
    }

    pub(crate) fn validation_source(&self) -> Option<&FolderPreviewSource> {
        match &self.source {
            TextureSource::Snapshot(source) => Some(source),
            _ => None,
        }
    }
}

impl std::ops::Deref for FolderPreviewTexture {
    type Target = TextureHandle;

    fn deref(&self) -> &Self::Target {
        &self.handle
    }
}

impl Borrow<TextureHandle> for FolderPreviewTexture {
    fn borrow(&self) -> &TextureHandle {
        &self.handle
    }
}

pub type FolderPreviewCache = lru::LruCache<PathBuf, FolderPreviewTexture>;

impl CacheManager {
    pub fn get_folder_preview(&mut self, path: &PathBuf) -> Option<&TextureHandle> {
        self.folder_preview_cache
            .get(path)
            .map(|entry| &entry.handle)
    }

    pub fn has_folder_preview(&self, path: &PathBuf) -> bool {
        self.folder_preview_cache.contains(path)
    }

    pub fn put_folder_preview(&mut self, path: PathBuf, handle: TextureHandle) {
        self.store_folder_texture(path, handle, TextureSource::Detached, true);
    }

    pub(crate) fn put_folder_preview_for_cover(
        &mut self,
        path: PathBuf,
        handle: TextureHandle,
        cover: Option<PathBuf>,
        snapshot: Option<FolderPreviewSource>,
        placeholder: bool,
    ) {
        // A failed extraction can keep a cover path for retry but show an empty folder.
        let has_media = cover.is_some() && !placeholder;
        let source = snapshot.map_or(TextureSource::Resolved(cover), TextureSource::Snapshot);
        self.store_folder_texture(path, handle, source, has_media);
    }

    fn store_folder_texture(
        &mut self,
        path: PathBuf,
        handle: TextureHandle,
        source: TextureSource,
        has_media: bool,
    ) {
        if self.folder_preview_cache.len() == self.folder_preview_cache.cap().get()
            && !self.folder_preview_cache.contains(&path)
        {
            self.folder_preview_trace.record_lru_eviction();
        }
        self.folder_preview_cache.put(
            path,
            FolderPreviewTexture {
                handle,
                has_media,
                source,
                recheck: false,
            },
        );
    }

    pub(crate) fn folder_preview_matches_cover(&self, folder: &Path, cover: &Path) -> Option<bool> {
        if let Some(texture) = self.folder_preview_cache.peek(folder) {
            match &texture.source {
                TextureSource::Snapshot(source) => {
                    return Some(source.matches_paths(folder, Some(cover)))
                }
                TextureSource::Resolved(stored) => return Some(stored.as_deref() == Some(cover)),
                TextureSource::Detached => {}
            }
        }
        self.folder_preview_rgba_cache
            .peek(folder)
            .map(|preview| preview.source.matches_paths(folder, Some(cover)))
    }

    pub(super) fn detach_folder_preview_cover(&mut self, folder: &Path) {
        // The old pixels can remain visible during refresh. A replay of the
        // new hint must not cancel the replacement already in progress.
        if let Some(entry) = self.folder_preview_cache.peek_mut(folder) {
            entry.source = TextureSource::Detached;
            entry.recheck = false;
        }
    }
}

#[test]
fn folder_preview_empty_texture_cannot_hide_a_restored_cover_after_ram_eviction() {
    use eframe::egui;
    let mut cache = CacheManager::new();
    let folder = PathBuf::from("folder");
    let cover = folder.join("image.png");
    let texture = egui::Context::default().load_texture(
        "empty",
        egui::ColorImage::filled([16, 16], egui::Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    cache.put_folder_preview_for_cover(folder.clone(), texture, None, None, false);
    assert!(!cache.folder_preview_cache.peek(&folder).unwrap().has_media);
    assert_eq!(
        cache.folder_preview_matches_cover(&folder, &cover),
        Some(false)
    );
    cache.invalidate_folder_preview_preserving_texture(&folder);
    assert!(!cache.folder_preview_cache.peek(&folder).unwrap().has_media);
    assert_eq!(cache.folder_preview_matches_cover(&folder, &cover), None);
}

#[test]
fn folder_preview_tracks_visible_media_through_refresh_and_rename() {
    use eframe::egui;
    let mut cache = CacheManager::new();
    let folder = PathBuf::from("folder");
    let renamed = PathBuf::from("renamed");
    let cover = folder.join("image.png");
    let texture = egui::Context::default().load_texture(
        "preview",
        egui::ColorImage::filled([16, 16], egui::Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    for placeholder in [true, false] {
        cache.put_folder_preview_for_cover(
            folder.clone(),
            texture.clone(),
            Some(cover.clone()),
            None,
            placeholder,
        );
        assert_eq!(
            cache.folder_preview_matches_cover(&folder, &cover),
            Some(true)
        );
        cache.invalidate_folder_preview_preserving_texture(&folder);
        let retained = cache.folder_preview_cache.peek(&folder).unwrap();
        assert_eq!(retained.has_media, !placeholder);
        assert!(cache.remap_folder_preview(&folder, &renamed));
        let moved = cache.folder_preview_cache.peek(&renamed).unwrap();
        assert_eq!(moved.has_media, !placeholder);
    }
}
