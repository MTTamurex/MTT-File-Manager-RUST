use super::CachedFolderPreview;
use crate::domain::folder_appearance::FolderPreviewVariant;
use crate::domain::folder_preview_validity::FolderPreviewValidity;
use crate::domain::thumbnail::{is_valid_rgba_buffer, MAX_FOLDER_PREVIEW_SIDE};
use crate::infrastructure::disk_cache::{FolderPreviewSource, ThumbnailDiskCache};
use eframe::egui::{Color32, ColorImage};
use fast_image_resize::{
    images::{Image, ImageRef},
    MulDiv, PixelType,
};
use std::path::PathBuf;
use std::sync::Arc;

pub struct FolderPreviewData {
    /// Placeholders never carry a reusable source identity.
    pub cache_source: Option<FolderPreviewSource>,
    /// Cached artwork is displayed while its source is validated separately.
    pub validation_pending: bool,
    // Keep the intent with the result. A soft listing reload may reset the
    // UI's loading markers while a replacement is being prepared.
    pub(super) mode: FolderPreviewRequestMode,
    /// Unavailable source: either generic artwork or, for a failed metadata
    /// read, no pixels. A failed SQLite write can still produce real artwork.
    pub(crate) placeholder: bool,
    pub retry_after_source_change: bool,
    pub cover_path: Option<PathBuf>,
    pub validity: FolderPreviewValidity,
    pub appearance: FolderPreviewVariant,
    pub path: PathBuf,
    /// Shared by the upload and the RAM cache. Completions carry no pixels.
    pub image: Option<Arc<ColorImage>>,
}

impl FolderPreviewData {
    /// Compositions and decoded WebP images both use straight alpha. Convert
    /// once on the worker, after checking dimensions and before handing off.
    pub(super) fn prepare_image(rgba: &[u8], width: u32, height: u32) -> Option<Arc<ColorImage>> {
        if !is_valid_rgba_buffer(width, height, MAX_FOLDER_PREVIEW_SIDE, rgba.len()) {
            log::warn!(
                "[FOLDER PREVIEW] Rejected invalid image ({width}x{height}, {} bytes)",
                rgba.len()
            );
            return None;
        }
        // Premultiply directly into egui's pixels using the same SIMD support
        // as composition. Keep the original straight alpha for cache writes.
        let src = ImageRef::new(width, height, rgba, PixelType::U8x4).ok()?;
        let mut image = ColorImage::filled([width as usize, height as usize], Color32::TRANSPARENT);
        let mut dst =
            Image::from_slice_u8(width, height, image.as_raw_mut(), PixelType::U8x4).ok()?;
        MulDiv::new().multiply_alpha(&src, &mut dst).ok()?;
        Some(Arc::new(image))
    }

    pub fn is_background_validation(&self) -> bool {
        self.mode == FolderPreviewRequestMode::ValidateCached
    }

    pub fn replaces_texture(&self) -> bool {
        self.mode != FolderPreviewRequestMode::Load
    }

    pub fn should_keep_texture(&self, size: [usize; 2]) -> bool {
        // An unavailable cover has no reusable pixels. Keep drawing the
        // previous texture until the successful thumbnail write wakes us.
        if self.placeholder {
            return true;
        }
        !self.replaces_texture()
            && self
                .image
                .as_ref()
                .is_some_and(|image| size[0] >= image.width() && size[1] >= image.height())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FolderPreviewRequestMode {
    Load,
    Refresh,
    ValidateCached,
}

#[derive(Clone, Debug)]
pub struct FolderPreviewRequest {
    pub(super) cached_preview: Option<CachedFolderPreview>,
    pub(super) validation_source: Option<FolderPreviewSource>,
    pub(crate) validity: FolderPreviewValidity,
    pub path: PathBuf,
    pub size_px: u32,
    pub cover_path: Option<PathBuf>,
    pub(super) mode: FolderPreviewRequestMode,
}

impl FolderPreviewRequest {
    /// The GPU already has these pixels. An unchanged source needs only a
    /// completion, even when its RGBA copy was evicted during navigation.
    pub(crate) fn recheck_texture(mut self, source: Option<&FolderPreviewSource>) -> Self {
        self.mode = FolderPreviewRequestMode::Refresh;
        self.validation_source = source.cloned();
        self
    }

    pub fn with_cached_preview(mut self, preview: Option<CachedFolderPreview>) -> Self {
        self.cached_preview = preview;
        self
    }

    pub fn with_validity(mut self, validity: FolderPreviewValidity) -> Self {
        self.validity = validity;
        self
    }

    pub fn require_validation(mut self, required: bool) -> Self {
        if required {
            self.mode = FolderPreviewRequestMode::Refresh;
            self.cached_preview = None;
        }
        self
    }

    pub fn new(path: PathBuf, size_px: u32, cover_path: Option<PathBuf>) -> Self {
        Self {
            cached_preview: None,
            validation_source: None,
            validity: Default::default(),
            path,
            size_px,
            cover_path,
            mode: FolderPreviewRequestMode::Load,
        }
    }

    pub(super) fn empty_result(&self, appearance: FolderPreviewVariant) -> FolderPreviewData {
        FolderPreviewData {
            cache_source: None,
            validation_pending: false,
            mode: self.mode,
            placeholder: false,
            retry_after_source_change: false,
            cover_path: self.cover_path.clone(),
            validity: self.validity.clone(),
            appearance,
            path: self.path.clone(),
            image: None,
        }
    }

    /// The folder cannot be probed without risking a cloud download. A known
    /// cover can still wake the preview when its file thumbnail is published.
    pub(super) fn offline_result(
        &self,
        appearance: FolderPreviewVariant,
        cache: &ThumbnailDiskCache,
    ) -> FolderPreviewData {
        if let Some(cover) = &self.cover_path {
            cache.observe_offline_cover(&self.path, cover, &self.validity);
        }
        self.empty_result(appearance)
    }
}

#[test]
fn folder_preview_offline_hint_waits_for_pixels_without_a_source_scan() {
    let cache = ThumbnailDiskCache::new_in_memory().unwrap();
    let folder = PathBuf::from("offline");
    let cover = folder.join("cover.jpg");
    let request = FolderPreviewRequest::new(folder.clone(), 512, Some(cover.clone()));
    let mut jobs = crate::domain::folder_preview_validity::FolderPreviewRequests::default();
    let cancelled = request.clone().with_validity(jobs.begin(&folder));
    jobs.invalidate(&folder);
    cancelled.offline_result(Default::default(), &cache);
    assert!(!cache.is_folder_cover(&cover));

    let result = request.offline_result(Default::default(), &cache);
    assert!(result.image.is_none() && !result.retry_after_source_change);
    assert!(cache.is_folder_cover(&cover));
    cache
        .put(&cover, std::time::UNIX_EPOCH, 512, &[255; 16], 2, 2)
        .unwrap();
    assert!(cache.take_changed_covers().contains(&(folder, cover)));
}
