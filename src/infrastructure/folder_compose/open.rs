use super::{resize_rgba, FolderCompositionLayers};
use image::{imageops, RgbaImage};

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
