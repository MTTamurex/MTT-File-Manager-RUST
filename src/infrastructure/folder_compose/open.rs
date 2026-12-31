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
    // Keep the existing cover size. The top inset includes the tab, so center
    // the fitted image between the flat rim and the base of the folder.
    let inner_h = layers.canvas_h - top - layers.content_margin_left;
    let scale = (f64::from(inner_w) / f64::from(width)).min(f64::from(inner_h) / f64::from(height));
    let fitted = [width, height].map(|n| ((f64::from(n) * scale).round() as u32).max(1));
    let cover = resize_rgba(content, [width, height], fitted, inner_h)?;
    let x = layers.content_margin_left + (inner_w - cover.width()) / 2;
    let y = (layers.body_top + layers.canvas_h - cover.height()) / 2;
    imageops::overlay(canvas, &cover, i64::from(x), i64::from(y));
    Some(())
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::domain::folder_appearance::FolderAppearance;

    #[test]
    fn open_preview_has_no_front_flap_or_paper_even_at_the_edges() {
        let composer = FolderComposer::try_new()
            .unwrap()
            .with_appearance(FolderAppearance::DarkSlateBlue);
        for size in BUCKET_OUTPUT_WIDTHS {
            // A transparent cover exposes every pixel underneath it.
            let (open, w, h) = composer
                .compose_preview(&[0; 4], [1, 1], size, FolderPreviewStyle::Open)
                .unwrap();
            let back = composer
                .back_img
                .resize(size, u32::MAX, imageops::FilterType::CatmullRom)
                .into_rgba8();
            assert_eq!(back.dimensions(), (w, h));
            let mut expected = RgbaImage::new(w, h);
            imageops::overlay(&mut expected, &back, 0, 0);
            assert!(open == expected.into_raw(), "unexpected layer at {w}x{h}");
        }
    }

    #[test]
    fn open_cover_is_centered_between_the_rim_and_base_at_every_size() {
        let composer = FolderComposer::try_new().unwrap();
        let color = [16, 90, 180, 255];
        for size in BUCKET_OUTPUT_WIDTHS {
            let (_, plain_w, plain_h) = composer.compose_empty_for_size(size);
            for [cw, ch] in [[16, 9], [4, 16], [32, 5]] {
                let cover = color.repeat((cw * ch) as usize);
                let (open, w, h) = composer
                    .compose_preview(&cover, [cw, ch], size, FolderPreviewStyle::Open)
                    .unwrap();
                assert_eq!((w, h), (plain_w, plain_h));
                let image = RgbaImage::from_raw(w, h, open).unwrap();
                let pixel = |y| image.get_pixel(w / 2, y).0;
                let rim = (0..h).find(|&y| pixel(y)[3] >= 128).unwrap();
                let top = (0..h).find(|&y| pixel(y) == color).unwrap();
                let bottom = (0..h).rfind(|&y| pixel(y) == color).unwrap() + 1;
                assert!((top - rim).abs_diff(h - bottom) <= 1);
                if size == 512 && [cw, ch] == [16, 9] {
                    let width = (0..w)
                        .filter(|&x| image.get_pixel(x, top).0 == color)
                        .count();
                    assert_eq!((width, bottom - top), (472, 266));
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
