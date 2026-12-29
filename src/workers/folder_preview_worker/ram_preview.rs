use super::FolderPreviewData;
use crate::domain::folder_appearance::FolderPreviewVariant;
use crate::infrastructure::disk_cache::FolderPreviewSource;
use eframe::egui::ColorImage;
use std::path::Path;
use std::sync::Arc;

impl FolderPreviewData {
    pub fn cached_preview(&self) -> Option<CachedFolderPreview> {
        if self.retry_after_source_change {
            return None;
        }
        Some(CachedFolderPreview {
            image: Arc::clone(self.image.as_ref()?),
            appearance: self.appearance,
            source: self.cache_source.clone()?,
        })
    }
}

/// Premultiplied pixels with the exact source identity that produced them.
#[derive(Clone, Debug)]
pub struct CachedFolderPreview {
    pub image: Arc<ColorImage>,
    pub appearance: FolderPreviewVariant,
    pub source: FolderPreviewSource,
}

impl CachedFolderPreview {
    pub fn matches_request(
        &self,
        folder: &Path,
        cover: Option<&Path>,
        bucket: u32,
        appearance: impl Into<FolderPreviewVariant>,
    ) -> bool {
        self.source.matches_paths(folder, cover)
            && self.image.width() >= bucket as usize
            && self.appearance == appearance.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::folder_appearance::{FolderAppearance, FolderPreviewStyle};
    use std::fs::{File, FileTimes};
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn folder_preview_ram_snapshot_requires_identity_size_and_appearance() {
        let dir = tempfile::tempdir().unwrap();
        let cover = dir.path().join("cover.jpg");
        let other = dir.path().join("other.jpg");
        std::fs::write(&cover, b"image").unwrap();
        std::fs::write(&other, b"image").unwrap();
        let source = FolderPreviewSource::capture(dir.path(), Some(&cover)).unwrap();
        let preview = CachedFolderPreview {
            image: FolderPreviewData::prepare_image(&[255; 16 * 16 * 4], 16, 16).unwrap(),
            appearance: FolderAppearance::Original.into(),
            source: source.clone(),
        };
        assert!(preview.matches_request(dir.path(), Some(&cover), 16, FolderAppearance::Original));
        let open = FolderPreviewVariant {
            style: FolderPreviewStyle::Open,
            ..Default::default()
        };
        assert!(!preview.matches_request(dir.path(), Some(&cover), 16, open));
        assert!(!preview.matches_request(dir.path(), None, 16, FolderAppearance::Original));
        assert!(!preview.matches_request(dir.path(), Some(&cover), 32, FolderAppearance::Original));
        assert!(!preview.matches_request(dir.path(), Some(&other), 16, FolderAppearance::Original));
        for appearance in FolderAppearance::ALL {
            assert_eq!(
                preview.matches_request(dir.path(), Some(&cover), 16, appearance),
                appearance == FolderAppearance::Original,
            );
        }
        File::options()
            .write(true)
            .open(&cover)
            .unwrap()
            .set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(100)))
            .unwrap();
        // Display no longer waits for metadata; background validation detects it.
        assert!(preview.matches_request(dir.path(), Some(&cover), 16, FolderAppearance::Original));
        assert!(!preview.source.is_current());
    }

    #[test]
    fn folder_preview_placeholders_and_obsolete_results_are_not_retained() {
        let dir = tempfile::tempdir().unwrap();
        let mut data = FolderPreviewData {
            validation_pending: false,
            mode: super::super::FolderPreviewRequestMode::Load,
            placeholder: true,
            cache_source: None,
            retry_after_source_change: false,
            cover_path: None,
            validity: Default::default(),
            appearance: FolderAppearance::Original.into(),
            path: dir.path().to_path_buf(),
            image: FolderPreviewData::prepare_image(&[255; 16 * 16 * 4], 16, 16),
        };
        // Unsafe/unavailable-cover placeholders have pixels, but no cache source.
        assert!(data.cached_preview().is_none());
        assert!(data.should_keep_texture([16, 16]));
        data.placeholder = false;
        data.mode = super::super::FolderPreviewRequestMode::Refresh;
        data.cover_path = Some(dir.path().join("cover.jpg"));
        // A failed write to SQLite does not turn valid pixels into a placeholder.
        assert!(!data.should_keep_texture([16, 16]));
        assert!(data.cached_preview().is_none());
        data.cover_path = None;
        data.cache_source = FolderPreviewSource::capture(dir.path(), None);
        assert!(data.cached_preview().is_some());
        data.retry_after_source_change = true;
        assert!(data.cached_preview().is_none());
        data.retry_after_source_change = false;
        data.image = None;
        assert!(data.cached_preview().is_none());
    }

    #[test]
    fn folder_preview_alpha_matches_egui_for_every_channel_and_opacity() {
        let pixels: Vec<_> = (0..=u16::MAX)
            .flat_map(|value| {
                let [channel, alpha] = value.to_le_bytes();
                [channel, 255 - channel, channel, alpha]
            })
            .collect();
        let image = FolderPreviewData::prepare_image(&pixels, 256, 256).unwrap();
        let expected = ColorImage::from_rgba_unmultiplied([256, 256], &pixels);
        assert_eq!(image.as_ref(), &expected);
    }

    #[test]
    fn folder_preview_preparation_validates_dimensions_and_converts_alpha_once() {
        let pixels = [10, 20, 30, 255, 100, 80, 60, 128, 1, 2, 3, 0];
        let image = FolderPreviewData::prepare_image(&pixels, 3, 1).unwrap();
        assert_eq!(
            image.as_raw(),
            &[10, 20, 30, 255, 50, 40, 30, 128, 0, 0, 0, 0]
        );
        assert!(FolderPreviewData::prepare_image(&pixels, 2, 1).is_none());
        assert!(FolderPreviewData::prepare_image(&pixels, u32::MAX, u32::MAX).is_none());
        assert!(FolderPreviewData::prepare_image(&[], 0, 0).is_none());
    }
}
