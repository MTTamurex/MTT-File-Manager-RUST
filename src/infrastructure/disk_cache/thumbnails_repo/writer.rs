//! Storing thumbnails.

use super::super::ThumbnailDiskCache;
use crate::domain::thumbnail::MAX_THUMBNAIL_SIDE;
use image::{DynamicImage, ImageBuffer, Rgba};
use rusqlite::params;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

impl ThumbnailDiskCache {
    /// Saves a thumbnail to SQLite with optimized compression
    /// [WRITER]
    pub fn put(
        &self,
        path: &Path,
        modified: SystemTime,
        requested_size: u32,
        rgba_data: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let id = Self::hash_path(path);
        let mod_time = modified
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;

        // Validate dimensions match data length
        let expected_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4));
        if expected_len != Some(rgba_data.len()) {
            return Err("Invalid RGBA data length".into());
        }

        let requested_size = requested_size.min(MAX_THUMBNAIL_SIDE);

        // Fast path: when dimensions are already within the thumbnail cap, skip DynamicImage creation and
        // resize entirely. Encode directly from the provided RGBA buffer.
        let (final_width, final_height, webp_data) =
            if width <= MAX_THUMBNAIL_SIDE && height <= MAX_THUMBNAIL_SIDE {
                let has_real_alpha = rgba_has_non_opaque_pixels(rgba_data);
                if has_real_alpha {
                    let encoder = webp::Encoder::from_rgba(rgba_data, width, height);
                    (width, height, encoder.encode(85.0))
                } else {
                    let rgb_data = rgba_to_rgb(rgba_data);
                    let encoder = webp::Encoder::from_rgb(&rgb_data, width, height);
                    (width, height, encoder.encode(85.0))
                }
            } else {
                // Slow path: resize from high-resolution source
                let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
                    ImageBuffer::from_raw(width, height, rgba_data.to_vec())
                        .ok_or("Failed to create image buffer")?;
                let dynamic_img = DynamicImage::ImageRgba8(img);
                let resized = dynamic_img.resize(
                    MAX_THUMBNAIL_SIDE,
                    MAX_THUMBNAIL_SIDE,
                    image::imageops::FilterType::CatmullRom,
                );
                let (fw, fh) = (resized.width(), resized.height());
                let has_real_alpha = rgba_has_non_opaque_pixels_nonstandard(&resized);
                let webp_data = if has_real_alpha {
                    let rgba_img = resized.to_rgba8();
                    let encoder = webp::Encoder::from_rgba(&rgba_img, fw, fh);
                    encoder.encode(85.0)
                } else {
                    let rgb_img = resized.to_rgb8();
                    let encoder = webp::Encoder::from_rgb(&rgb_img, fw, fh);
                    encoder.encode(85.0)
                };
                (fw, fh, webp_data)
            };

        // Save to SQLite
        let db = self.write_lock();
        let path_str = path.to_string_lossy().to_string();

        let modified_nanos = modified
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
            .to_string();
        db.execute(
            "INSERT OR REPLACE INTO thumbnails
             (id, path, data, modified_at, created_at, width, height, requested_size, modified_nanos)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                id,
                path_str,
                webp_data.to_vec(),
                mod_time,
                now,
                final_width as i64,
                final_height as i64,
                requested_size as i64,
                modified_nanos
            ],
        )?;

        log::trace!(
            "[DB-PUT] OK id={} {}x{} req_size={} path={:?}",
            &id[..8],
            final_width,
            final_height,
            requested_size,
            path.file_name()
        );

        Ok(())
    }
}

/// Check if any pixel in the RGBA buffer has a non-opaque alpha channel.
/// Sampling every 4th byte (the alpha channel) provides an approximate
/// check that is much faster than scanning every pixel for large images.
fn rgba_has_non_opaque_pixels(data: &[u8]) -> bool {
    // Alpha bytes are at offsets 3, 7, 11, ...
    data.iter().skip(3).step_by(4).any(|&a| a != 255)
}

/// Check if a DynamicImage has real transparency (non-opaque alpha).
/// Used for the resize path where we already have a DynamicImage.
fn rgba_has_non_opaque_pixels_nonstandard(img: &DynamicImage) -> bool {
    if !img.color().has_alpha() {
        return false;
    }
    let rgba = img.to_rgba8();
    rgba.pixels().any(|p| p.0[3] != 255)
}

/// Convert RGBA buffer to RGB by stripping the alpha channel.
/// More memory-efficient than creating a DynamicImage for the common case
/// of opaque thumbnails.
fn rgba_to_rgb(rgba: &[u8]) -> Vec<u8> {
    let pixel_count = rgba.len() / 4;
    let mut rgb = Vec::with_capacity(pixel_count * 3);
    for chunk in rgba.as_chunks::<4>().0 {
        rgb.extend_from_slice(&chunk[..3]);
    }
    rgb
}
