use super::FolderCompositionLayers;
use image::{imageops, DynamicImage, RgbaImage};

/// Fit the entire cover below the tab, leaving the colored shell visible as a frame.
pub(super) fn paint(
    canvas: &mut RgbaImage,
    layers: &FolderCompositionLayers,
    content: RgbaImage,
    top: u32,
    inner_w: u32,
) {
    // Match the bottom edge of the frame to the side edges.
    let inner_h = layers.canvas_h - top - layers.content_margin_left;
    let cover = DynamicImage::ImageRgba8(content)
        .resize(inner_w, inner_h, imageops::FilterType::CatmullRom)
        .into_rgba8();
    let x = layers.content_margin_left + (inner_w - cover.width()) / 2;
    let y = top + (inner_h - cover.height()) / 2;
    imageops::overlay(canvas, &cover, i64::from(x), i64::from(y));
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::domain::folder_appearance::FolderAppearance;

    #[test]
    fn open_preview_preserves_both_ends_of_the_cover_and_the_empty_icon() {
        let color = FolderAppearance::Custom([80, 120, 160]);
        let empty = FolderComposer::try_new()
            .unwrap()
            .with_appearance(color)
            .compose_empty();
        let composer = FolderComposer::try_new()
            .unwrap()
            .with_variant(FolderPreviewVariant {
                color,
                style: FolderPreviewStyle::Open,
            });
        assert_eq!(composer.compose_empty(), empty);
        for (w, h) in [(12, 48), (64, 36)] {
            let mut pixels = [0, 255, 0, 255].repeat(w * h / 2);
            pixels.extend([255, 0, 255, 255].repeat(w * h / 2));
            let (pixels, width, height) = composer.compose(&pixels, w as u32, h as u32).unwrap();
            let image = RgbaImage::from_raw(width, height, pixels).unwrap();
            let layers = composer.layers_for(width);
            let top = layers.back_y + layers.content_margin_top;
            assert_eq!(image.get_pixel(20, 5), layers.back.get_pixel(20, 5));
            assert_eq!(image.get_pixel(width / 2, top + 10).0, [0, 255, 0, 255]);
            assert_eq!(
                image.get_pixel(width / 2, height - 20).0,
                [255, 0, 255, 255]
            );
            assert_eq!(
                image.get_pixel(4, height / 2),
                layers.back.get_pixel(4, height / 2 - layers.back_y)
            );
        }
        assert!(composer.compose(&[0; 5], 1, 1).is_none());
        assert!(composer.compose(&[], u32::MAX, u32::MAX).is_none());
    }
}
