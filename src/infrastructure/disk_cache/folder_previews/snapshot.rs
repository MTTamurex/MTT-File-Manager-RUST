use crate::infrastructure::folder_compose::resize_rgba;
use image::RgbaImage;

/// Keep libwebp's allocation alive until the worker has prepared the texture.
/// Only RGB images and smaller scroll sizes need a new RGBA buffer.
pub(crate) enum SnapshotImage {
    Decoded(webp::WebPImage),
    Rgba(RgbaImage),
}

impl SnapshotImage {
    pub(super) fn from_webp(image: webp::WebPImage) -> Self {
        if image.is_alpha() {
            Self::Decoded(image)
        } else {
            Self::Rgba(image.to_image().into_rgba8())
        }
    }

    pub(crate) fn rgba(&self) -> (&[u8], u32, u32) {
        match self {
            Self::Decoded(image) => (image, image.width(), image.height()),
            Self::Rgba(image) => (image.as_raw(), image.width(), image.height()),
        }
    }

    pub(super) fn resize_to_width(self, target_width: u32) -> Option<Self> {
        let (pixels, width, height) = self.rgba();
        let expected_len = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if width == 0 || height == 0 || target_width == 0 || pixels.len() != expected_len {
            return None;
        }
        if width <= target_width {
            return Some(self);
        }
        let scale = f64::from(target_width) / f64::from(width);
        let target_height = ((f64::from(height) * scale).round() as u32).max(1);
        resize_rgba(
            pixels,
            [width, height],
            [target_width, target_height],
            target_height,
        )
        .map(Self::Rgba)
    }

    pub(super) fn into_vec(self) -> Vec<u8> {
        match self {
            Self::Decoded(image) => image.to_vec(),
            Self::Rgba(image) => image.into_raw(),
        }
    }
}

/// Cached artwork read without consulting the source filesystem.
/// The fingerprint must be checked asynchronously before treating it as fresh.
pub(crate) struct FolderPreviewSnapshot {
    pub image: SnapshotImage,
    pub created_at: i64,
    pub fingerprint: Option<String>,
    pub cover_hash: Option<[u8; 32]>,
    /// Recovered from SQLite only when the caller didn't supply a cover.
    pub stored_cover: Option<std::path::PathBuf>,
}

impl FolderPreviewSnapshot {
    pub fn into_pixels(self) -> (Vec<u8>, u32, u32, i64) {
        let (_, width, height) = self.image.rgba();
        (self.image.into_vec(), width, height, self.created_at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_preview_snapshot_keeps_webp_pixels_until_resizing() {
        let rgba = [30, 60, 90, 127].repeat(32 * 16);
        let encoded = webp::Encoder::from_rgba(&rgba, 32, 16).encode_lossless();
        let decoded = webp::Decoder::new(&encoded).decode().unwrap();
        let original = decoded.as_ptr();
        let full = SnapshotImage::from_webp(decoded)
            .resize_to_width(32)
            .unwrap();
        assert_eq!(full.rgba().0.as_ptr(), original);
        assert_eq!(full.rgba(), (rgba.as_slice(), 32, 16));
        let small = full.resize_to_width(16).unwrap();
        assert_eq!(small.rgba(), (&rgba[..16 * 8 * 4], 16, 8));
    }

    #[test]
    fn folder_preview_snapshot_expands_opaque_webp_to_rgba() {
        let rgb = [1, 2, 3].repeat(8 * 4);
        let encoded = webp::Encoder::from_rgb(&rgb, 8, 4).encode_lossless();
        let decoded = webp::Decoder::new(&encoded).decode().unwrap();
        assert!(!decoded.is_alpha());
        let image = SnapshotImage::from_webp(decoded);
        assert_eq!(image.into_vec(), [1, 2, 3, 255].repeat(8 * 4));
    }
}
