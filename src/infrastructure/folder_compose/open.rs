use super::{resize_rgba, FolderCompositionLayers};
use image::{imageops, Pixel, RgbaImage};

/// The flap also contributes to the antialiased sides and bottom. Move those
/// pixels into the shared background once per size, leaving the opaque body
/// free for the cover. Classic must not blend the same edge a second time.
pub(super) fn share_outline(background: &mut RgbaImage, front: &mut RgbaImage, front_y: u32) {
    let front_x = (background.width() - front.width()) / 2;
    for (x, y, flap) in front.enumerate_pixels_mut() {
        let back = background.get_pixel_mut(front_x + x, front_y + y);
        if back[3] < 255 && flap[3] != 0 {
            back.blend(flap);
            flap[3] = 0;
        }
    }
}

/// Fit the entire cover below the tab, leaving the colored shell visible as a frame.
pub(super) fn paint(
    canvas: &mut RgbaImage,
    layers: &FolderCompositionLayers,
    content: &[u8],
    [width, height]: [u32; 2],
    top: u32,
    inner_w: u32,
) -> Option<()> {
    // Match the bottom edge of the frame to the side edges.
    let inner_h = layers.canvas_h - top - layers.content_margin_left;
    let scale = (f64::from(inner_w) / f64::from(width)).min(f64::from(inner_h) / f64::from(height));
    let fitted = [width, height].map(|n| ((f64::from(n) * scale).round() as u32).max(1));
    let cover = resize_rgba(content, [width, height], fitted, inner_h)?;
    let x = layers.content_margin_left + (inner_w - cover.width()) / 2;
    let y = top + (inner_h - cover.height()) / 2;
    imageops::overlay(canvas, &cover, i64::from(x), i64::from(y));
    Some(())
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::domain::folder_appearance::FolderAppearance;

    #[test]
    fn open_preview_has_the_same_silhouette_as_the_plain_folder_at_every_size() {
        let composer = FolderComposer::try_new()
            .unwrap()
            .with_appearance(FolderAppearance::DarkSlateBlue);
        let cover = [16, 90, 180, 255].repeat(16 * 9);
        for size in BUCKET_OUTPUT_WIDTHS {
            let (plain, w, h) = composer.compose_empty_for_size(size);
            let (open, ow, oh) = composer
                .compose_preview(&cover, [16, 9], size, FolderPreviewStyle::Open)
                .unwrap();
            assert_eq!((ow, oh), (w, h));
            let plain = plain.as_chunks::<4>().0;
            let open = open.as_chunks::<4>().0;
            for (index, (a, b)) in plain.iter().zip(open).enumerate() {
                // Blending the sheet over opaque pixels can round alpha to 254.
                // Compare the entire RGBA contour, including both lower corners.
                if a[3].min(b[3]) < 254 {
                    assert_eq!(
                        a,
                        b,
                        "different outline at ({}, {}) in {w}x{h}",
                        index % w as usize,
                        index / w as usize,
                    );
                }
            }
        }
    }

    #[test]
    fn open_preview_preserves_both_ends_of_the_cover_and_the_empty_icon() {
        let color = FolderAppearance::Custom([80, 120, 160]);
        let composer = FolderComposer::try_new().unwrap().with_appearance(color);
        let empty = composer.compose_empty();
        let open = |pixels: &[u8], w, h| {
            composer.compose_preview(pixels, [w, h], DEFAULT_OUTPUT_W, FolderPreviewStyle::Open)
        };
        for (w, h) in [(12, 48), (64, 36)] {
            let mut pixels = [0, 255, 0, 255].repeat(w * h / 2);
            pixels.extend([255, 0, 255, 255].repeat(w * h / 2));
            let (pixels, width, height) = open(&pixels, w as u32, h as u32).unwrap();
            let image = RgbaImage::from_raw(width, height, pixels).unwrap();
            let layers = composer.layers_for(width);
            let top = layers.back_y + layers.content_margin_top;
            assert_eq!(image.get_pixel(20, 5), layers.background.get_pixel(20, 5));
            assert_eq!(image.get_pixel(width / 2, top + 10).0, [0, 255, 0, 255]);
            assert_eq!(
                image.get_pixel(width / 2, height - 20).0,
                [255, 0, 255, 255]
            );
            assert_eq!(
                image.get_pixel(4, height / 2),
                layers.background.get_pixel(4, height / 2)
            );
        }
        assert_eq!(composer.compose_empty(), empty);
        assert!(open(&[0; 5], 1, 1).is_none());
        assert!(open(&[], u32::MAX, u32::MAX).is_none());
    }
}
